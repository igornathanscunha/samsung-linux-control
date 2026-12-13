#!/usr/bin/env bash
set -euo pipefail

project_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
local_root="${HOME:?HOME must be set}/.local"
service_name="io.github.samsung_linux_control"
service_executable="/usr/libexec/battery-service"

for command_name in cargo install sudo systemctl busctl awk readlink sleep; do
    if ! command -v "$command_name" >/dev/null 2>&1; then
        printf 'Required command not found: %s\n' "$command_name" >&2
        exit 1
    fi
done

printf 'Building the D-Bus service...\n'
cargo build \
    --manifest-path "$project_root/Cargo.toml" \
    --target-dir "$project_root/target" \
    --release \
    --bin battery-service

printf 'Installing the COSMIC applet for %s...\n' "${USER:-current user}"
cargo install --path "$project_root" --root "$local_root" --force --bin samsung-linux-control
install -Dm0644 \
    "$project_root/resources/io.github.samsung-linux-control.desktop" \
    "$local_root/share/applications/io.github.samsung-linux-control.desktop"

sudo -v

if ! busctl --system list >/dev/null; then
    printf 'Unable to connect to the system D-Bus; no system files were updated.\n' >&2
    exit 1
fi

service_pid_for_name() {
    local owner status line pid

    if ! owner="$(busctl --system call \
        org.freedesktop.DBus \
        /org/freedesktop/DBus \
        org.freedesktop.DBus \
        NameHasOwner \
        s "$service_name" 2>/dev/null)"; then
        printf 'Unable to query the D-Bus owner for %s.\n' "$service_name" >&2
        return 2
    fi

    if [[ "$owner" == "b false" ]]; then
        return 1
    fi
    if [[ "$owner" != "b true" ]]; then
        printf 'D-Bus returned an unexpected owner result for %s: %s\n' \
            "$service_name" "$owner" >&2
        return 2
    fi

    if ! status="$(busctl --system status "$service_name" 2>/dev/null)"; then
        printf 'Unable to identify the active D-Bus process for %s.\n' "$service_name" >&2
        return 2
    fi

    while IFS= read -r line; do
        if [[ "$line" == PID=* ]]; then
            pid="${line#PID=}"
            if [[ "$pid" =~ ^[1-9][0-9]*$ ]]; then
                printf '%s\n' "$pid"
                return 0
            fi
            printf 'D-Bus returned an invalid PID for %s.\n' "$service_name" >&2
            return 2
        fi
    done <<< "$status"

    printf 'D-Bus did not report a PID for %s.\n' "$service_name" >&2
    return 2
}

if active_pid="$(service_pid_for_name)"; then
    process_status="/proc/$active_pid/status"
    if ! process_uid="$(sudo awk '$1 == "Uid:" { print $2; exit }' "$process_status")"; then
        printf 'Cannot verify the active service process (PID %s); aborting.\n' "$active_pid" >&2
        exit 1
    fi

    if ! process_executable="$(sudo readlink "/proc/$active_pid/exe")"; then
        printf 'Cannot identify the executable for active service PID %s; aborting.\n' \
            "$active_pid" >&2
        exit 1
    fi
    if [[ "$process_uid" != "0" ]] ||
        [[ "$process_executable" != "$service_executable" &&
            "$process_executable" != "$service_executable (deleted)" ]]; then
        printf 'Refusing to stop unexpected D-Bus owner PID %s (%s, UID %s).\n' \
            "$active_pid" "$process_executable" "$process_uid" >&2
        exit 1
    fi

    printf 'Stopping active D-Bus service (PID %s)...\n' "$active_pid"
    sudo kill -TERM "$active_pid"
    stopped=false
    for attempt in {1..100}; do
        if [[ ! -e "/proc/$active_pid" ]]; then
            if current_pid="$(service_pid_for_name)"; then
                if [[ "$current_pid" != "$active_pid" ]]; then
                    printf 'A new process (PID %s) claimed the D-Bus service; aborting update.\n' \
                        "$current_pid" >&2
                    exit 1
                fi
            else
                lookup_status=$?
                if [[ "$lookup_status" -eq 1 ]]; then
                    stopped=true
                    break
                fi
                exit 1
            fi
        fi
        sleep 0.1
    done
    if [[ "$stopped" != true ]]; then
        printf 'Service PID %s did not exit within 10 seconds; refusing to replace it.\n' \
            "$active_pid" >&2
        exit 1
    fi
else
    lookup_status=$?
    if [[ "$lookup_status" -ne 1 ]]; then
        exit 1
    fi
    printf 'No active D-Bus service process found.\n'
fi

printf 'Installing the system service and authorization policy...\n'
sudo install -Dm0755 \
    "$project_root/target/release/battery-service" \
    "$service_executable"
sudo install -Dm0644 \
    "$project_root/resources/dbus-1/system-services/io.github.samsung_linux_control.service" \
    /usr/share/dbus-1/system-services/io.github.samsung_linux_control.service
sudo install -Dm0644 \
    "$project_root/resources/dbus-1/system.d/io.github.samsung_linux_control.conf" \
    /usr/share/dbus-1/system.d/io.github.samsung_linux_control.conf
sudo install -Dm0644 \
    "$project_root/resources/polkit-1/actions/io.github.samsung_linux_control.policy" \
    /usr/share/polkit-1/actions/io.github.samsung_linux_control.policy
sudo systemctl reload dbus.service

printf '\nInstallation/update complete.\n'
printf 'If the applet is already in the panel, remove and add it again to load the new version.\n'
