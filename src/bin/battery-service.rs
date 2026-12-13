use std::{collections::HashMap, fs, io, path::Path};

use zbus::{Connection, connection::Builder, fdo, interface, message::Header};
use zbus_polkit::policykit1::{AuthorityProxy, CheckAuthorizationFlags, Subject};

const SERVICE_NAME: &str = "io.github.samsung_linux_control";
const OBJECT_PATH: &str = "/io/github/samsung_linux_control/Battery";
const SET_CHARGE_LIMIT_ACTION: &str = "io.github.samsung_linux_control.set-charge-limit";
const SET_PLATFORM_PROFILE_ACTION: &str = "io.github.samsung_linux_control.set-platform-profile";
const SET_LID_OPEN_ACTION: &str = "io.github.samsung_linux_control.set-power-on-lid-open";
const SET_BLOCK_RECORDING_ACTION: &str = "io.github.samsung_linux_control.set-block-recording";
const SET_USB_CHARGING_ACTION: &str = "io.github.samsung_linux_control.set-usb-charging";
const SET_KEYBOARD_BACKLIGHT_ACTION: &str =
    "io.github.samsung_linux_control.set-keyboard-backlight";
const POWER_SUPPLIES_PATH: &str = "/sys/class/power_supply";
const PLATFORM_PROFILE_CHOICES_PATH: &str = "/sys/firmware/acpi/platform_profile_choices";
const PLATFORM_PROFILE_PATH: &str = "/sys/firmware/acpi/platform_profile";
const LID_OPEN_CURRENT_VALUE_PATH: &str =
    "/sys/class/firmware-attributes/samsung-galaxybook/attributes/power_on_lid_open/current_value";
const LID_OPEN_POSSIBLE_VALUES_PATH: &str = "/sys/class/firmware-attributes/samsung-galaxybook/attributes/power_on_lid_open/possible_values";
const BLOCK_RECORDING_CURRENT_VALUE_PATH: &str =
    "/sys/class/firmware-attributes/samsung-galaxybook/attributes/block_recording/current_value";
const BLOCK_RECORDING_POSSIBLE_VALUES_PATH: &str =
    "/sys/class/firmware-attributes/samsung-galaxybook/attributes/block_recording/possible_values";
const USB_CHARGING_CURRENT_VALUE_PATH: &str =
    "/sys/class/firmware-attributes/samsung-galaxybook/attributes/usb_charging/current_value";
const USB_CHARGING_POSSIBLE_VALUES_PATH: &str =
    "/sys/class/firmware-attributes/samsung-galaxybook/attributes/usb_charging/possible_values";
const KEYBOARD_BACKLIGHT_BRIGHTNESS_PATH: &str =
    "/sys/class/leds/samsung-galaxybook::kbd_backlight/brightness";
const KEYBOARD_BACKLIGHT_MAX_BRIGHTNESS_PATH: &str =
    "/sys/class/leds/samsung-galaxybook::kbd_backlight/max_brightness";

struct BatteryService;

#[interface(name = "io.github.samsung_linux_control.Battery1")]
impl BatteryService {
    fn get_charge_limits(&self) -> fdo::Result<Vec<(String, u8)>> {
        read_charge_limits().map_err(fdo::Error::Failed)
    }

    fn get_power_on_lid_open(&self) -> fdo::Result<(bool, bool)> {
        Ok(
            match read_power_on_lid_open().map_err(fdo::Error::Failed)? {
                Some(enabled) => (true, enabled),
                None => (false, false),
            },
        )
    }

    async fn set_power_on_lid_open(
        &self,
        enabled: bool,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<bool> {
        if read_power_on_lid_open()
            .map_err(fdo::Error::Failed)?
            .is_none()
        {
            return Err(fdo::Error::NotSupported(
                "O firmware não oferece a opção de ligar ao abrir a tampa.".to_owned(),
            ));
        }

        authorize(connection, &header, SET_LID_OPEN_ACTION).await?;
        write_power_on_lid_open(enabled)
    }

    fn get_block_recording(&self) -> fdo::Result<(bool, bool)> {
        Ok(match read_block_recording().map_err(fdo::Error::Failed)? {
            Some(blocked) => (true, blocked),
            None => (false, false),
        })
    }

    async fn set_block_recording(
        &self,
        blocked: bool,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<bool> {
        if read_block_recording()
            .map_err(fdo::Error::Failed)?
            .is_none()
        {
            return Err(fdo::Error::NotSupported(
                "O firmware não oferece o bloqueio de gravação.".to_owned(),
            ));
        }

        authorize(connection, &header, SET_BLOCK_RECORDING_ACTION).await?;
        write_block_recording(blocked)
    }

    fn get_usb_charging(&self) -> fdo::Result<(bool, bool)> {
        Ok(match read_usb_charging().map_err(fdo::Error::Failed)? {
            Some(enabled) => (true, enabled),
            None => (false, false),
        })
    }

    async fn set_usb_charging(
        &self,
        enabled: bool,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<bool> {
        if read_usb_charging().map_err(fdo::Error::Failed)?.is_none() {
            return Err(fdo::Error::NotSupported(
                "O firmware não oferece a opção de carregamento USB.".to_owned(),
            ));
        }

        authorize(connection, &header, SET_USB_CHARGING_ACTION).await?;
        write_usb_charging(enabled)
    }

    fn get_keyboard_backlight(&self) -> fdo::Result<(bool, u32, u32)> {
        Ok(
            match read_keyboard_backlight().map_err(fdo::Error::Failed)? {
                Some((brightness, max_brightness)) => (true, brightness, max_brightness),
                None => (false, 0, 0),
            },
        )
    }

    async fn set_keyboard_backlight(
        &self,
        brightness: u32,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        let Some((_, max_brightness)) = read_keyboard_backlight().map_err(fdo::Error::Failed)?
        else {
            return Err(fdo::Error::NotSupported(
                "O dispositivo não oferece controle da luz do teclado.".to_owned(),
            ));
        };
        if brightness > max_brightness {
            return Err(fdo::Error::InvalidArgs(format!(
                "A intensidade deve estar entre 0 e {max_brightness}: {brightness}"
            )));
        }

        authorize(connection, &header, SET_KEYBOARD_BACKLIGHT_ACTION).await?;
        write_keyboard_backlight(brightness)
    }

    async fn set_platform_profile(
        &self,
        profile: &str,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        let choices = read_platform_profile_choices().map_err(fdo::Error::Failed)?;
        if !is_available_profile(profile, &choices) {
            return Err(fdo::Error::InvalidArgs(format!(
                "Perfil não anunciado pelo kernel: {profile}"
            )));
        }

        authorize(connection, &header, SET_PLATFORM_PROFILE_ACTION).await?;
        write_platform_profile(profile)
    }

    async fn set_charge_limit(
        &self,
        battery: &str,
        percent: u8,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        if !is_supported_limit(percent) {
            return Err(fdo::Error::InvalidArgs(format!(
                "O valor deve estar entre 80 e 95, ou ser 100 para desativar: {percent}"
            )));
        }
        if !is_battery_name(battery) {
            return Err(fdo::Error::InvalidArgs(format!(
                "Nome de bateria inválido: {battery}"
            )));
        }

        authorize(connection, &header, SET_CHARGE_LIMIT_ACTION).await?;
        write_charge_limit(battery, percent)
    }
}

fn parse_firmware_toggle_value(value: &str, setting: &str) -> Result<bool, String> {
    match value.trim() {
        "0" => Ok(false),
        "1" => Ok(true),
        value => Err(format!("Valor inesperado para {setting}: {value}")),
    }
}

fn read_firmware_toggle(current_value_path: &str, setting: &str) -> Result<Option<bool>, String> {
    let value = match fs::read_to_string(current_value_path) {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{current_value_path}: {error}")),
    };
    parse_firmware_toggle_value(&value, setting).map(Some)
}

fn read_power_on_lid_open() -> Result<Option<bool>, String> {
    read_firmware_toggle(LID_OPEN_CURRENT_VALUE_PATH, "ligar ao abrir a tampa")
}

fn read_block_recording() -> Result<Option<bool>, String> {
    read_firmware_toggle(
        BLOCK_RECORDING_CURRENT_VALUE_PATH,
        "bloquear câmera e microfone",
    )
}

fn read_usb_charging() -> Result<Option<bool>, String> {
    read_firmware_toggle(USB_CHARGING_CURRENT_VALUE_PATH, "carregamento USB")
}

fn parse_firmware_toggle_values(values: &str, setting: &str) -> Result<Vec<bool>, String> {
    let values = values
        .split(|character: char| character == ';' || character.is_whitespace())
        .filter(|value| !value.is_empty())
        .map(|value| parse_firmware_toggle_value(value, setting))
        .collect::<Result<Vec<_>, _>>()?;
    if values.is_empty() {
        return Err(format!("O firmware não anunciou valores para {setting}."));
    }
    Ok(values)
}

fn read_firmware_toggle_values(path: &str, setting: &str) -> Result<Vec<bool>, String> {
    let values = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    parse_firmware_toggle_values(&values, setting)
}

fn write_firmware_toggle(
    current_value_path: &str,
    possible_values_path: &str,
    setting: &str,
    enabled: bool,
) -> fdo::Result<bool> {
    let values =
        read_firmware_toggle_values(possible_values_path, setting).map_err(fdo::Error::Failed)?;
    if !values.contains(&enabled) {
        return Err(fdo::Error::NotSupported(format!(
            "O firmware não permite alterar {setting} para o estado solicitado."
        )));
    }

    fs::write(current_value_path, if enabled { "1\n" } else { "0\n" })
        .map_err(|error| fdo::Error::Failed(format!("{current_value_path}: {error}")))?;
    let actual = read_firmware_toggle(current_value_path, setting)
        .map_err(fdo::Error::Failed)?
        .ok_or_else(|| fdo::Error::Failed(format!("{setting} deixou de estar disponível.")))?;
    if actual != enabled {
        return Err(fdo::Error::Failed(format!(
            "O firmware não confirmou o estado solicitado para {setting}."
        )));
    }
    Ok(actual)
}

fn write_power_on_lid_open(enabled: bool) -> fdo::Result<bool> {
    write_firmware_toggle(
        LID_OPEN_CURRENT_VALUE_PATH,
        LID_OPEN_POSSIBLE_VALUES_PATH,
        "a opção de ligar ao abrir a tampa",
        enabled,
    )
}

fn write_block_recording(blocked: bool) -> fdo::Result<bool> {
    write_firmware_toggle(
        BLOCK_RECORDING_CURRENT_VALUE_PATH,
        BLOCK_RECORDING_POSSIBLE_VALUES_PATH,
        "o bloqueio de câmera e microfone",
        blocked,
    )
}

fn write_usb_charging(enabled: bool) -> fdo::Result<bool> {
    write_firmware_toggle(
        USB_CHARGING_CURRENT_VALUE_PATH,
        USB_CHARGING_POSSIBLE_VALUES_PATH,
        "carregamento USB",
        enabled,
    )
}

fn parse_keyboard_brightness(value: &str, attribute: &str) -> Result<u32, String> {
    value
        .trim()
        .parse::<u32>()
        .map_err(|error| format!("Valor inválido em {attribute}: {error}"))
}

fn validate_keyboard_brightness(brightness: u32, max_brightness: u32) -> Result<(), String> {
    if max_brightness == 0 || brightness > max_brightness {
        return Err(format!(
            "Intensidade de luz do teclado inválida: {brightness}/{max_brightness}"
        ));
    }
    Ok(())
}

fn read_keyboard_backlight() -> Result<Option<(u32, u32)>, String> {
    let brightness = match fs::read_to_string(KEYBOARD_BACKLIGHT_BRIGHTNESS_PATH) {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{KEYBOARD_BACKLIGHT_BRIGHTNESS_PATH}: {error}")),
    };
    let max_brightness = fs::read_to_string(KEYBOARD_BACKLIGHT_MAX_BRIGHTNESS_PATH)
        .map_err(|error| format!("{KEYBOARD_BACKLIGHT_MAX_BRIGHTNESS_PATH}: {error}"))?;
    let brightness = parse_keyboard_brightness(&brightness, "brightness")?;
    let max_brightness = parse_keyboard_brightness(&max_brightness, "max_brightness")?;
    validate_keyboard_brightness(brightness, max_brightness)?;
    Ok(Some((brightness, max_brightness)))
}

fn write_keyboard_backlight(brightness: u32) -> fdo::Result<u32> {
    let Some((_, max_brightness)) = read_keyboard_backlight().map_err(fdo::Error::Failed)? else {
        return Err(fdo::Error::NotSupported(
            "O dispositivo não oferece controle da luz do teclado.".to_owned(),
        ));
    };
    validate_keyboard_brightness(brightness, max_brightness).map_err(fdo::Error::InvalidArgs)?;

    fs::write(
        KEYBOARD_BACKLIGHT_BRIGHTNESS_PATH,
        format!("{brightness}\n"),
    )
    .map_err(|error| {
        fdo::Error::Failed(format!("{KEYBOARD_BACKLIGHT_BRIGHTNESS_PATH}: {error}"))
    })?;
    let actual = read_keyboard_backlight()
        .map_err(fdo::Error::Failed)?
        .map(|(brightness, _)| brightness)
        .ok_or_else(|| {
            fdo::Error::Failed("O controle da luz do teclado desapareceu.".to_owned())
        })?;
    if actual != brightness {
        return Err(fdo::Error::Failed(format!(
            "O sistema informou intensidade {actual} após solicitar {brightness}."
        )));
    }
    Ok(actual)
}

fn read_platform_profile_choices() -> Result<Vec<String>, String> {
    let choices = fs::read_to_string(PLATFORM_PROFILE_CHOICES_PATH)
        .map_err(|error| format!("{PLATFORM_PROFILE_CHOICES_PATH}: {error}"))?;
    let choices: Vec<String> = choices.split_whitespace().map(str::to_owned).collect();
    if choices.is_empty() {
        return Err("O kernel não anunciou perfis de energia.".to_owned());
    }
    Ok(choices)
}

fn is_available_profile(profile: &str, choices: &[String]) -> bool {
    choices.iter().any(|choice| choice == profile)
}

fn write_platform_profile(profile: &str) -> fdo::Result<String> {
    let choices = read_platform_profile_choices().map_err(fdo::Error::Failed)?;
    if !is_available_profile(profile, &choices) {
        return Err(fdo::Error::InvalidArgs(format!(
            "Perfil não anunciado pelo kernel: {profile}"
        )));
    }

    fs::write(PLATFORM_PROFILE_PATH, format!("{profile}\n"))
        .map_err(|error| fdo::Error::Failed(format!("{PLATFORM_PROFILE_PATH}: {error}")))?;
    let actual = fs::read_to_string(PLATFORM_PROFILE_PATH)
        .map_err(|error| fdo::Error::Failed(format!("{PLATFORM_PROFILE_PATH}: {error}")))?;
    let actual = actual.trim().to_owned();
    if actual != profile {
        return Err(fdo::Error::Failed(format!(
            "O kernel informou o perfil '{actual}' após solicitar '{profile}'."
        )));
    }
    Ok(actual)
}

fn is_battery_name(name: &str) -> bool {
    name.strip_prefix("BAT").is_some_and(|suffix| {
        !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn is_supported_limit(percent: u8) -> bool {
    (80..=95).contains(&percent) || percent == 100
}

fn read_charge_limits() -> Result<Vec<(String, u8)>, String> {
    let entries = match fs::read_dir(POWER_SUPPLIES_PATH) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{POWER_SUPPLIES_PATH}: {error}")),
    };
    let mut limits = Vec::new();

    for entry in entries {
        let entry = entry.map_err(|error| format!("Não foi possível listar baterias: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_battery_name(&name) {
            continue;
        }

        let attribute = entry.path().join("charge_control_end_threshold");
        let value = match fs::read_to_string(&attribute) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("{}: {error}", attribute.display())),
        };
        let percent = parse_charge_limit(&value)
            .map_err(|error| format!("{}: {error}", attribute.display()))?;
        limits.push((name, percent));
    }

    limits.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(limits)
}

fn parse_charge_limit(value: &str) -> Result<u8, String> {
    let percent = value
        .trim()
        .parse::<u8>()
        .map_err(|error| format!("Valor de limite inválido: {error}"))?;
    if !(1..=100).contains(&percent) {
        return Err(format!(
            "Limite fora do intervalo aceito pelo kernel: {percent}"
        ));
    }
    Ok(percent)
}

fn write_charge_limit(battery: &str, percent: u8) -> fdo::Result<()> {
    if !is_battery_name(battery) {
        return Err(fdo::Error::InvalidArgs(format!(
            "Nome de bateria inválido: {battery}"
        )));
    }
    if !is_supported_limit(percent) {
        return Err(fdo::Error::InvalidArgs(format!(
            "Valor de limite não permitido: {percent}"
        )));
    }

    let attribute = Path::new(POWER_SUPPLIES_PATH)
        .join(battery)
        .join("charge_control_end_threshold");
    fs::write(&attribute, format!("{percent}\n"))
        .map_err(|error| fdo::Error::Failed(format!("{}: {error}", attribute.display())))
}

async fn authorize(connection: &Connection, header: &Header<'_>, action: &str) -> fdo::Result<()> {
    let subject = Subject::new_for_message_header(header).map_err(|error| {
        fdo::Error::Failed(format!(
            "Não foi possível identificar o solicitante: {error}"
        ))
    })?;
    let authority = AuthorityProxy::new(connection).await.map_err(|error| {
        fdo::Error::Failed(format!("Não foi possível conectar ao PolicyKit: {error}"))
    })?;
    let result = authority
        .check_authorization(
            &subject,
            action,
            &HashMap::<&str, &str>::new(),
            CheckAuthorizationFlags::ALLOW_USER_INTERACTION,
            "",
        )
        .await
        .map_err(|error| fdo::Error::Failed(format!("Falha na autorização PolicyKit: {error}")))?;

    if result.is_authorized {
        Ok(())
    } else {
        Err(fdo::Error::AccessDenied(
            "A alteração solicitada não foi autorizada.".to_owned(),
        ))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _connection = Builder::system()
        .name(SERVICE_NAME)
        .serve_at(OBJECT_PATH, BatteryService)
        .build()
        .await?;

    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        is_available_profile, is_battery_name, is_supported_limit, parse_charge_limit,
        parse_firmware_toggle_value, parse_firmware_toggle_values, parse_keyboard_brightness,
        validate_keyboard_brightness,
    };

    #[test]
    fn parses_firmware_toggle_values() {
        assert_eq!(parse_firmware_toggle_value("0\n", "lid setting"), Ok(false));
        assert_eq!(parse_firmware_toggle_value("1", "lid setting"), Ok(true));
        assert!(parse_firmware_toggle_value("enabled", "lid setting").is_err());
        assert_eq!(
            parse_firmware_toggle_values("0;1", "block recording"),
            Ok(vec![false, true])
        );
        assert!(parse_firmware_toggle_values("0;2", "block recording").is_err());
    }

    #[test]
    fn validates_keyboard_backlight_brightness() {
        assert_eq!(parse_keyboard_brightness("2\n", "brightness"), Ok(2));
        assert!(parse_keyboard_brightness("bright", "brightness").is_err());
        assert!(validate_keyboard_brightness(0, 3).is_ok());
        assert!(validate_keyboard_brightness(3, 3).is_ok());
        assert!(validate_keyboard_brightness(4, 3).is_err());
        assert!(validate_keyboard_brightness(0, 0).is_err());
    }

    #[test]
    fn only_accepts_profiles_announced_by_the_kernel() {
        let choices = vec![
            "quiet".to_owned(),
            "balanced".to_owned(),
            "custom".to_owned(),
        ];
        assert!(is_available_profile("quiet", &choices));
        assert!(is_available_profile("custom", &choices));
        assert!(!is_available_profile("performance", &choices));
        assert!(!is_available_profile("../../etc/passwd", &choices));
    }

    #[test]
    fn only_accepts_battery_device_names() {
        assert!(is_battery_name("BAT1"));
        assert!(!is_battery_name("BAT"));
        assert!(!is_battery_name("BAT1/../../etc/passwd"));
        assert!(!is_battery_name("AC"));
    }

    #[test]
    fn charge_limit_range_matches_the_applet_controls() {
        assert!(is_supported_limit(80));
        assert!(is_supported_limit(95));
        assert!(is_supported_limit(100));
        assert!(!is_supported_limit(79));
        assert!(!is_supported_limit(96));
    }

    #[test]
    fn parses_kernel_charge_limit_values() {
        assert_eq!(parse_charge_limit("100\n"), Ok(100));
        assert!(parse_charge_limit("not-a-number").is_err());
        assert!(parse_charge_limit("101").is_err());
    }
}
