use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Available(String),
    Unavailable,
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticCheck {
    pub label: String,
    pub status: CheckStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticSection {
    pub title: String,
    pub checks: Vec<DiagnosticCheck>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticReport {
    pub sections: Vec<DiagnosticSection>,
}

impl DiagnosticReport {
    fn new() -> Self {
        Self {
            sections: Vec::new(),
        }
    }

    fn push_section(&mut self, title: &str, checks: Vec<DiagnosticCheck>) {
        self.sections.push(DiagnosticSection {
            title: title.to_owned(),
            checks,
        });
    }
}

fn check(label: &str, status: CheckStatus) -> DiagnosticCheck {
    DiagnosticCheck {
        label: label.to_owned(),
        status,
    }
}

fn read_value(path: &Path) -> CheckStatus {
    match fs::read_to_string(path) {
        Ok(value) => CheckStatus::Available(value.trim().to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => CheckStatus::Unavailable,
        Err(error) => CheckStatus::Error(format!("Falha ao ler {}: {error}", path.display())),
    }
}

fn samsung_devices(root: &Path) -> CheckStatus {
    let path = root.join("bus/acpi/devices");
    let entries = match fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return CheckStatus::Unavailable;
        }
        Err(error) => {
            return CheckStatus::Error(format!("Falha ao listar {}: {error}", path.display()));
        }
    };

    let mut devices = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                return CheckStatus::Error(format!("Falha ao listar {}: {error}", path.display()));
            }
        };
        let device_name = entry.file_name().to_string_lossy().into_owned();
        let hid_path = entry.path().join("hid");
        let hid = match fs::read_to_string(&hid_path) {
            Ok(hid) => hid.trim().to_owned(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                return CheckStatus::Error(format!("Falha ao ler {}: {error}", hid_path.display()));
            }
        };
        if !hid.starts_with("SAM") {
            continue;
        }

        let driver_path = root
            .join("bus/platform/devices")
            .join(&device_name)
            .join("driver");
        let driver = match fs::canonicalize(&driver_path) {
            Ok(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                "driver não identificado".to_owned()
            }
            Err(error) => format!("driver: {error}"),
        };
        devices.push(format!("{device_name} ({hid}), {driver}"));
    }

    if devices.is_empty() {
        CheckStatus::Unavailable
    } else {
        devices.sort();
        CheckStatus::Available(devices.join("; "))
    }
}

fn platform_profile_checks(root: &Path) -> Vec<DiagnosticCheck> {
    let profile_root = root.join("firmware/acpi");
    let choices = read_value(&profile_root.join("platform_profile_choices"));
    let current = read_value(&profile_root.join("platform_profile"));

    vec![
        check("Perfis de energia", choices),
        check("Perfil de energia atual", current),
    ]
}

fn firmware_attribute_check(root: &Path, name: &str, label: &str) -> DiagnosticCheck {
    let attribute_root = root
        .join("class/firmware-attributes/samsung-galaxybook/attributes")
        .join(name);
    let current = read_value(&attribute_root.join("current_value"));
    let possible = read_value(&attribute_root.join("possible_values"));
    let status = match (current, possible) {
        (CheckStatus::Error(error), _) | (_, CheckStatus::Error(error)) => {
            CheckStatus::Error(error)
        }
        (CheckStatus::Available(current), CheckStatus::Available(possible)) => {
            CheckStatus::Available(format!("atual: {current}; opções: {possible}"))
        }
        (CheckStatus::Available(current), CheckStatus::Unavailable) => {
            CheckStatus::Available(format!("atual: {current}"))
        }
        (CheckStatus::Unavailable, _) => CheckStatus::Unavailable,
    };
    check(label, status)
}

fn battery_checks(root: &Path) -> Vec<DiagnosticCheck> {
    let path = root.join("class/power_supply");
    let entries = match fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return vec![check("Baterias", CheckStatus::Unavailable)];
        }
        Err(error) => {
            return vec![check(
                "Baterias",
                CheckStatus::Error(format!("Falha ao listar {}: {error}", path.display())),
            )];
        }
    };

    let mut batteries: Vec<PathBuf> = match entries
        .map(|entry| {
            entry.map(|entry| {
                let name = entry.file_name();
                (name.to_string_lossy().starts_with("BAT"), entry.path())
            })
        })
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(entries) => entries
            .into_iter()
            .filter_map(|(is_battery, path)| is_battery.then_some(path))
            .collect(),
        Err(error) => {
            return vec![check(
                "Baterias",
                CheckStatus::Error(format!("Falha ao listar {}: {error}", path.display())),
            )];
        }
    };
    batteries.sort();

    if batteries.is_empty() {
        return vec![check("Baterias", CheckStatus::Unavailable)];
    }

    batteries
        .into_iter()
        .map(|battery| {
            let name = battery.file_name().unwrap_or_default().to_string_lossy();
            check(
                &format!("Limite de carga ({name})"),
                read_value(&battery.join("charge_control_end_threshold")),
            )
        })
        .collect()
}

fn keyboard_backlight_check(root: &Path) -> DiagnosticCheck {
    let path = root.join("class/leds/samsung-galaxybook::kbd_backlight");
    let current = read_value(&path.join("brightness"));
    let max = read_value(&path.join("max_brightness"));
    let status = match (current, max) {
        (CheckStatus::Error(error), _) | (_, CheckStatus::Error(error)) => {
            CheckStatus::Error(error)
        }
        (CheckStatus::Available(current), CheckStatus::Available(max)) => {
            CheckStatus::Available(format!("{current}/{max}"))
        }
        (CheckStatus::Unavailable, _) | (CheckStatus::Available(_), CheckStatus::Unavailable) => {
            CheckStatus::Unavailable
        }
    };
    check("Luz do teclado (atual/máximo)", status)
}

pub fn collect() -> DiagnosticReport {
    collect_from_sysfs(Path::new("/sys"))
}

fn collect_from_sysfs(root: &Path) -> DiagnosticReport {
    let mut report = DiagnosticReport::new();
    report.push_section(
        "Dispositivo",
        vec![check("Dispositivos ACPI Samsung", samsung_devices(root))],
    );
    report.push_section("Energia", platform_profile_checks(root));
    report.push_section(
        "Recursos do firmware",
        vec![
            firmware_attribute_check(root, "power_on_lid_open", "Ligar ao abrir a tampa"),
            firmware_attribute_check(root, "block_recording", "Bloqueio de câmera e microfone"),
            firmware_attribute_check(root, "usb_charging", "Carregamento USB"),
        ],
    );
    report.push_section(
        "Bateria e teclado",
        battery_checks(root)
            .into_iter()
            .chain(std::iter::once(keyboard_backlight_check(root)))
            .collect(),
    );
    report
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::{CheckStatus, collect_from_sysfs};

    fn temporary_sysfs() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock is after Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "samsung-linux-control-diagnostics-{}-{nonce}",
            std::process::id()
        ))
    }

    fn write(root: &Path, path: &str, value: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("attribute has a parent"))
            .expect("create test sysfs directories");
        fs::write(path, value).expect("write test sysfs attribute");
    }

    fn status<'a>(report: &'a super::DiagnosticReport, label: &str) -> &'a CheckStatus {
        report
            .sections
            .iter()
            .flat_map(|section| &section.checks)
            .find(|check| check.label == label)
            .map(|check| &check.status)
            .expect("diagnostic check exists")
    }

    #[test]
    fn collects_available_resources_and_reports_missing_ones() {
        let root = temporary_sysfs();
        write(&root, "bus/acpi/devices/SAM0430:00/hid", "SAM0430\n");
        write(
            &root,
            "firmware/acpi/platform_profile_choices",
            "low-power quiet balanced performance\n",
        );
        write(&root, "firmware/acpi/platform_profile", "balanced\n");
        write(
            &root,
            "class/firmware-attributes/samsung-galaxybook/attributes/power_on_lid_open/current_value",
            "1\n",
        );
        write(
            &root,
            "class/firmware-attributes/samsung-galaxybook/attributes/power_on_lid_open/possible_values",
            "0;1\n",
        );
        write(
            &root,
            "class/power_supply/BAT1/charge_control_end_threshold",
            "100\n",
        );
        write(
            &root,
            "class/leds/samsung-galaxybook::kbd_backlight/brightness",
            "2\n",
        );
        write(
            &root,
            "class/leds/samsung-galaxybook::kbd_backlight/max_brightness",
            "3\n",
        );

        let report = collect_from_sysfs(&root);

        assert_eq!(
            status(&report, "Dispositivos ACPI Samsung"),
            &CheckStatus::Available("SAM0430:00 (SAM0430), driver não identificado".to_owned())
        );
        assert_eq!(
            status(&report, "Perfis de energia"),
            &CheckStatus::Available("low-power quiet balanced performance".to_owned())
        );
        assert_eq!(
            status(&report, "Ligar ao abrir a tampa"),
            &CheckStatus::Available("atual: 1; opções: 0;1".to_owned())
        );
        assert_eq!(
            status(&report, "Limite de carga (BAT1)"),
            &CheckStatus::Available("100".to_owned())
        );
        assert_eq!(
            status(&report, "Luz do teclado (atual/máximo)"),
            &CheckStatus::Available("2/3".to_owned())
        );
        assert_eq!(
            status(&report, "Bloqueio de câmera e microfone"),
            &CheckStatus::Unavailable
        );

        fs::remove_dir_all(root).expect("remove test sysfs tree");
    }

    #[test]
    fn reports_missing_sysfs_resources_as_unavailable() {
        let root = temporary_sysfs();
        fs::create_dir_all(&root).expect("create empty test sysfs root");
        let report = collect_from_sysfs(&root);

        assert_eq!(
            status(&report, "Dispositivos ACPI Samsung"),
            &CheckStatus::Unavailable
        );
        assert_eq!(status(&report, "Baterias"), &CheckStatus::Unavailable);
        assert_eq!(
            status(&report, "Luz do teclado (atual/máximo)"),
            &CheckStatus::Unavailable
        );

        fs::remove_dir_all(root).expect("remove test sysfs tree");
    }
}
