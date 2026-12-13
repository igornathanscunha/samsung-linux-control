use std::{collections::HashMap, fs, io, rc::Rc, time::Duration};

use cosmic::iced::platform_specific::shell::wayland::commands::popup::{destroy_popup, get_popup};
use cosmic::iced::{Length, Limits, Subscription, Task, window::Id};
use cosmic::prelude::*;
use cosmic::widget;
use samsung_linux_control::diagnostics::{
    CheckStatus, DiagnosticReport, collect as collect_diagnostics,
};
use samsung_linux_control::i18n::{
    Language, LanguagePreference, load_preference, save_preference, text,
};
use zbus::Connection;

const PROFILE_CHOICES_PATH: &str = "/sys/firmware/acpi/platform_profile_choices";
const CURRENT_PROFILE_PATH: &str = "/sys/firmware/acpi/platform_profile";

#[zbus::proxy(
    interface = "io.github.samsung_linux_control.Battery1",
    default_service = "io.github.samsung_linux_control",
    default_path = "/io/github/samsung_linux_control/Battery"
)]
trait BatteryControl {
    async fn get_charge_limits(&self) -> zbus::Result<Vec<(String, u8)>>;

    async fn get_power_on_lid_open(&self) -> zbus::Result<(bool, bool)>;

    async fn get_block_recording(&self) -> zbus::Result<(bool, bool)>;

    async fn get_usb_charging(&self) -> zbus::Result<(bool, bool)>;

    async fn get_keyboard_backlight(&self) -> zbus::Result<(bool, u32, u32)>;

    #[zbus(allow_interactive_auth)]
    async fn set_power_on_lid_open(&self, enabled: bool) -> zbus::Result<bool>;

    #[zbus(allow_interactive_auth)]
    async fn set_block_recording(&self, blocked: bool) -> zbus::Result<bool>;

    #[zbus(allow_interactive_auth)]
    async fn set_usb_charging(&self, enabled: bool) -> zbus::Result<bool>;

    #[zbus(allow_interactive_auth)]
    async fn set_keyboard_backlight(&self, brightness: u32) -> zbus::Result<u32>;

    #[zbus(allow_interactive_auth)]
    async fn set_platform_profile(&self, profile: &str) -> zbus::Result<String>;

    #[zbus(allow_interactive_auth)]
    async fn set_charge_limit(&self, battery: &str, percent: u8) -> zbus::Result<()>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProfileInfo {
    choices: Vec<String>,
    current: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum ProfileStatus {
    #[default]
    Unavailable,
    Available(ProfileInfo),
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LidOpenStatus {
    #[default]
    Unavailable,
    Available(bool),
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BlockRecordingStatus {
    #[default]
    Unavailable,
    Available(bool),
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UsbChargingStatus {
    #[default]
    Unavailable,
    Available(bool),
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyboardBacklight {
    current: u32,
    selected: u32,
    max: u32,
    applying: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum KeyboardBacklightStatus {
    #[default]
    Unavailable,
    Available(KeyboardBacklight),
    Error(String),
}

fn parse_profile_info(choices: &str, current: &str) -> Result<ProfileInfo, String> {
    let choices: Vec<String> = choices.split_whitespace().map(str::to_owned).collect();
    let current = current.trim().to_owned();

    if choices.is_empty() || current.is_empty() {
        return Err("O kernel não retornou perfis de energia válidos.".to_owned());
    }

    if !choices.contains(&current) {
        return Err(format!(
            "O perfil atual '{current}' não está entre as opções anunciadas pelo kernel."
        ));
    }

    Ok(ProfileInfo { choices, current })
}

fn read_profile_status() -> ProfileStatus {
    let choices = match fs::read_to_string(PROFILE_CHOICES_PATH) {
        Ok(choices) => choices,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return ProfileStatus::Unavailable;
        }
        Err(error) => {
            return ProfileStatus::Error(format!("{PROFILE_CHOICES_PATH}: {error}"));
        }
    };

    let current = match fs::read_to_string(CURRENT_PROFILE_PATH) {
        Ok(current) => current,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return ProfileStatus::Unavailable;
        }
        Err(error) => return ProfileStatus::Error(format!("{CURRENT_PROFILE_PATH}: {error}")),
    };

    match parse_profile_info(&choices, &current) {
        Ok(profiles) => ProfileStatus::Available(profiles),
        Err(error) => ProfileStatus::Error(error),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatteryLimit {
    name: String,
    percent: u8,
    selected_percent: u8,
    disabled: bool,
    applying: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BatteryStatus {
    #[default]
    Unavailable,
    Available(Vec<BatteryLimit>),
    Error(String),
}

impl BatteryStatus {
    fn available_limit_mut(&mut self, battery: &str) -> Option<&mut BatteryLimit> {
        match self {
            Self::Available(limits) => limits.iter_mut().find(|limit| limit.name == battery),
            Self::Unavailable | Self::Error(_) => None,
        }
    }
}

fn charge_limit_tile_label(percent: u8, language: Language) -> String {
    format!(
        "{} · {percent}%",
        text(language, "Limite de carga", "Charge limit")
    )
}

fn toggle_tile(
    language: Language,
    title: String,
    active: bool,
    applying: bool,
    icon_name: &str,
    on_press: Message,
) -> Element<'static, Message> {
    let mut content = widget::Column::new()
        .align_x(cosmic::iced::Alignment::Center)
        .spacing(4)
        .width(Length::Fill)
        .push(widget::icon::from_name(icon_name).size(26).icon())
        .push(
            widget::text(title)
                .width(Length::Fill)
                .align_x(cosmic::iced::alignment::Horizontal::Center),
        );
    if applying {
        content = content.push(
            widget::text(text(language, "Aplicando...", "Applying..."))
                .align_x(cosmic::iced::alignment::Horizontal::Center),
        );
    }
    let content = widget::container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(cosmic::iced::alignment::Horizontal::Center)
        .align_y(cosmic::iced::alignment::Vertical::Center);

    widget::button::custom(content)
        .width(Length::Fill)
        .height(Length::Fixed(96.0))
        .padding(8)
        .class(if active {
            cosmic::widget::button::ButtonClass::Suggested
        } else {
            cosmic::widget::button::ButtonClass::Standard
        })
        .on_press_maybe((!applying).then_some(on_press))
        .into()
}

struct SettingsList<'a, Message> {
    items: Vec<Element<'a, Message>>,
}

impl<'a, Message: 'static> SettingsList<'a, Message> {
    fn new() -> Self {
        Self { items: Vec::new() }
    }

    fn push(mut self, item: impl Into<Element<'a, Message>>) -> Self {
        self.items.push(item.into());
        self
    }

    fn into_element(self) -> Element<'a, Message> {
        let spacing = cosmic::theme::spacing();
        let item_padding = [spacing.space_xxs, spacing.space_m];
        let mut column = widget::Column::with_capacity(self.items.len().saturating_mul(2));

        for (index, item) in self.items.into_iter().enumerate() {
            if index > 0 {
                let divider = widget::divider::horizontal::default().class(
                    cosmic::theme::Rule::custom(|theme| cosmic::iced::widget::rule::Style {
                        color: theme.current_container().component.base.into(),
                        radius: 0.0.into(),
                        fill_mode: cosmic::iced::widget::rule::FillMode::Full,
                        snap: true,
                    }),
                );
                column = column.push(
                    widget::container(divider)
                        .padding([0, 0])
                        .width(Length::Fill),
                );
            }

            let row = widget::Row::new()
                .push(widget::container(item))
                .push(widget::space().height(32))
                .align_y(cosmic::iced::Alignment::Center)
                .width(Length::Fill);
            column = column.push(
                widget::container(row)
                    .padding(item_padding)
                    .width(Length::Fill),
            );
        }

        widget::container(column)
            .class(cosmic::theme::Container::List)
            .into()
    }
}

fn slider_class(disabled: bool) -> cosmic::theme::style::iced::Slider {
    use cosmic::iced::widget::slider::{Status, Style};

    fn muted_style(theme: &cosmic::theme::Theme, status: Status) -> Style {
        let mut style = <cosmic::theme::Theme as cosmic::iced::widget::slider::Catalog>::style(
            theme,
            &cosmic::theme::style::iced::Slider::Standard,
            status,
        );
        style.rail.backgrounds.0 = style.rail.backgrounds.0.scale_alpha(0.35);
        style.rail.backgrounds.1 = style.rail.backgrounds.1.scale_alpha(0.35);
        style.rail.border.color = style.rail.border.color.scale_alpha(0.35);
        style.handle.background = style.handle.background.scale_alpha(0.35);
        style.handle.border_color = style.handle.border_color.scale_alpha(0.35);
        style.breakpoint.color = style.breakpoint.color.scale_alpha(0.35);
        style
    }

    if !disabled {
        return cosmic::theme::style::iced::Slider::Standard;
    }

    cosmic::theme::style::iced::Slider::Custom {
        active: Rc::new(|theme| muted_style(theme, Status::Active)),
        hovered: Rc::new(|theme| muted_style(theme, Status::Hovered)),
        dragging: Rc::new(|theme| muted_style(theme, Status::Dragged)),
    }
}

fn charge_limit_slider_class(disabled: bool) -> cosmic::theme::style::iced::Slider {
    use cosmic::iced::widget::slider::{HandleShape, Status, Style};

    fn style(theme: &cosmic::theme::Theme, status: Status, disabled: bool) -> Style {
        let mut style = <cosmic::theme::Theme as cosmic::iced::widget::slider::Catalog>::style(
            theme,
            &cosmic::theme::style::iced::Slider::Standard,
            status,
        );
        let rail_color = style.rail.backgrounds.1;
        style.rail.backgrounds = (rail_color, rail_color);
        style.rail.width = 6.0;
        style.rail.border.radius = 3.0.into();
        style.handle.shape = HandleShape::Circle { radius: 9.0 };
        style.handle.background =
            cosmic::iced::Background::Color(theme.current_container().component.base.into());
        style.handle.border_color = theme.cosmic().accent.base.into();
        style.handle.border_width = 2.0;

        if disabled {
            style.rail.backgrounds.0 = style.rail.backgrounds.0.scale_alpha(0.35);
            style.rail.backgrounds.1 = style.rail.backgrounds.1.scale_alpha(0.35);
            style.handle.background = style.handle.background.scale_alpha(0.35);
            style.handle.border_color = style.handle.border_color.scale_alpha(0.35);
        }

        style
    }

    cosmic::theme::style::iced::Slider::Custom {
        active: Rc::new(move |theme| style(theme, Status::Active, disabled)),
        hovered: Rc::new(move |theme| style(theme, Status::Hovered, disabled)),
        dragging: Rc::new(move |theme| style(theme, Status::Dragged, disabled)),
    }
}

fn update_selected_percent(limit: &mut BatteryLimit, percent: u8) {
    if !limit.disabled {
        limit.selected_percent = percent.clamp(80, 95);
    }
}

async fn read_battery_status() -> BatteryStatus {
    let connection = match Connection::system().await {
        Ok(connection) => connection,
        Err(error) => {
            return BatteryStatus::Error(format!("Não foi possível conectar ao serviço: {error}"));
        }
    };
    let proxy = match BatteryControlProxy::new(&connection).await {
        Ok(proxy) => proxy,
        Err(error) => {
            return BatteryStatus::Error(format!("Não foi possível acessar o serviço: {error}"));
        }
    };
    let reported_limits = match proxy.get_charge_limits().await {
        Ok(limits) => limits,
        Err(error) => {
            return BatteryStatus::Error(format!("Falha ao consultar limite de carga: {error}"));
        }
    };
    let mut limits = Vec::new();

    for (name, percent) in reported_limits {
        if let Err(error) = validate_charge_limit(percent) {
            return BatteryStatus::Error(format!("{name}: {error}"));
        }
        limits.push(BatteryLimit {
            name,
            percent,
            selected_percent: percent.clamp(80, 95),
            disabled: percent == 100,
            applying: false,
        });
    }

    if limits.is_empty() {
        BatteryStatus::Unavailable
    } else {
        BatteryStatus::Available(limits)
    }
}

async fn read_lid_open_status() -> LidOpenStatus {
    let connection = match Connection::system().await {
        Ok(connection) => connection,
        Err(error) => {
            return LidOpenStatus::Error(format!("Não foi possível conectar ao serviço: {error}"));
        }
    };
    let proxy = match BatteryControlProxy::new(&connection).await {
        Ok(proxy) => proxy,
        Err(error) => {
            return LidOpenStatus::Error(format!("Não foi possível acessar o serviço: {error}"));
        }
    };
    match proxy.get_power_on_lid_open().await {
        Ok((true, enabled)) => LidOpenStatus::Available(enabled),
        Ok((false, _)) => LidOpenStatus::Unavailable,
        Err(error) => LidOpenStatus::Error(format!(
            "Falha ao consultar a opção de ligar ao abrir a tampa: {error}"
        )),
    }
}

async fn read_block_recording_status() -> BlockRecordingStatus {
    let connection = match Connection::system().await {
        Ok(connection) => connection,
        Err(error) => {
            return BlockRecordingStatus::Error(format!(
                "Não foi possível conectar ao serviço: {error}"
            ));
        }
    };
    let proxy = match BatteryControlProxy::new(&connection).await {
        Ok(proxy) => proxy,
        Err(error) => {
            return BlockRecordingStatus::Error(format!(
                "Não foi possível acessar o serviço: {error}"
            ));
        }
    };
    match proxy.get_block_recording().await {
        Ok((true, blocked)) => BlockRecordingStatus::Available(blocked),
        Ok((false, _)) => BlockRecordingStatus::Unavailable,
        Err(error) => BlockRecordingStatus::Error(format!(
            "Falha ao consultar o bloqueio de câmera e microfone: {error}"
        )),
    }
}

async fn read_usb_charging_status() -> UsbChargingStatus {
    let connection = match Connection::system().await {
        Ok(connection) => connection,
        Err(error) => {
            return UsbChargingStatus::Error(format!(
                "Não foi possível conectar ao serviço: {error}"
            ));
        }
    };
    let proxy = match BatteryControlProxy::new(&connection).await {
        Ok(proxy) => proxy,
        Err(error) => {
            return UsbChargingStatus::Error(format!(
                "Não foi possível acessar o serviço: {error}"
            ));
        }
    };
    match proxy.get_usb_charging().await {
        Ok((true, enabled)) => UsbChargingStatus::Available(enabled),
        Ok((false, _)) => UsbChargingStatus::Unavailable,
        Err(error) => {
            UsbChargingStatus::Error(format!("Falha ao consultar o carregamento USB: {error}"))
        }
    }
}

fn parse_keyboard_backlight(current: u32, max: u32) -> Result<KeyboardBacklight, String> {
    if max == 0 || current > max {
        return Err(format!(
            "Intensidade de luz do teclado inválida: {current}/{max}"
        ));
    }
    Ok(KeyboardBacklight {
        current,
        selected: current,
        max,
        applying: false,
    })
}

async fn read_keyboard_backlight_status() -> KeyboardBacklightStatus {
    let connection = match Connection::system().await {
        Ok(connection) => connection,
        Err(error) => {
            return KeyboardBacklightStatus::Error(format!(
                "Não foi possível conectar ao serviço: {error}"
            ));
        }
    };
    let proxy = match BatteryControlProxy::new(&connection).await {
        Ok(proxy) => proxy,
        Err(error) => {
            return KeyboardBacklightStatus::Error(format!(
                "Não foi possível acessar o serviço: {error}"
            ));
        }
    };
    match proxy.get_keyboard_backlight().await {
        Ok((true, current, max)) => match parse_keyboard_backlight(current, max) {
            Ok(backlight) => KeyboardBacklightStatus::Available(backlight),
            Err(error) => KeyboardBacklightStatus::Error(error),
        },
        Ok((false, _, _)) => KeyboardBacklightStatus::Unavailable,
        Err(error) => {
            KeyboardBacklightStatus::Error(format!("Falha ao consultar a luz do teclado: {error}"))
        }
    }
}

fn validate_charge_limit(percent: u8) -> Result<(), String> {
    if (1..=100).contains(&percent) {
        Ok(())
    } else {
        Err(format!(
            "Limite fora do intervalo aceito pelo kernel: {percent}"
        ))
    }
}

fn preserve_battery_selection(previous: &BatteryStatus, updated: BatteryStatus) -> BatteryStatus {
    let BatteryStatus::Available(mut updated_limits) = updated else {
        return updated;
    };
    if let BatteryStatus::Available(previous_limits) = previous {
        for updated_limit in &mut updated_limits {
            if let Some(previous_limit) = previous_limits
                .iter()
                .find(|limit| limit.name == updated_limit.name)
            {
                updated_limit.selected_percent = previous_limit.selected_percent;
                updated_limit.disabled = previous_limit.disabled;
                updated_limit.applying = previous_limit.applying;
            }
        }
    }
    BatteryStatus::Available(updated_limits)
}

fn preserve_keyboard_backlight_selection(
    previous: &KeyboardBacklightStatus,
    updated: KeyboardBacklightStatus,
) -> KeyboardBacklightStatus {
    let KeyboardBacklightStatus::Available(mut updated_backlight) = updated else {
        return updated;
    };
    if let KeyboardBacklightStatus::Available(previous_backlight) = previous {
        updated_backlight.selected = previous_backlight.selected.min(updated_backlight.max);
        updated_backlight.applying = previous_backlight.applying;
    }
    KeyboardBacklightStatus::Available(updated_backlight)
}

fn update_selected_keyboard_brightness(backlight: &mut KeyboardBacklight, brightness: u32) {
    if !backlight.applying {
        backlight.selected = brightness.min(backlight.max);
    }
}

async fn apply_battery_limit(battery: String, percent: u8) -> Result<u8, String> {
    let connection = Connection::system()
        .await
        .map_err(|error| format!("Não foi possível conectar ao serviço: {error}"))?;
    let proxy = BatteryControlProxy::new(&connection)
        .await
        .map_err(|error| format!("Não foi possível acessar o serviço: {error}"))?;
    proxy
        .set_charge_limit(&battery, percent)
        .await
        .map_err(|error| format!("Falha ao alterar o limite de carga: {error}"))?;

    let limits = proxy.get_charge_limits().await.map_err(|error| {
        format!("A alteração foi enviada, mas não foi possível verificá-la: {error}")
    })?;
    let actual = limits
        .into_iter()
        .find_map(|(name, actual)| (name == battery).then_some(actual))
        .ok_or_else(|| format!("A bateria {battery} não está mais disponível"))?;
    if actual != percent {
        return Err(format!(
            "O sistema informou {actual}% após solicitar {percent}%."
        ));
    }
    Ok(actual)
}

async fn apply_platform_profile(profile: String) -> Result<String, String> {
    let connection = Connection::system()
        .await
        .map_err(|error| format!("Não foi possível conectar ao serviço: {error}"))?;
    let proxy = BatteryControlProxy::new(&connection)
        .await
        .map_err(|error| format!("Não foi possível acessar o serviço: {error}"))?;
    proxy
        .set_platform_profile(&profile)
        .await
        .map_err(|error| format!("Falha ao alterar o perfil de energia: {error}"))
}

async fn apply_power_on_lid_open(enabled: bool) -> Result<bool, String> {
    let connection = Connection::system()
        .await
        .map_err(|error| format!("Não foi possível conectar ao serviço: {error}"))?;
    let proxy = BatteryControlProxy::new(&connection)
        .await
        .map_err(|error| format!("Não foi possível acessar o serviço: {error}"))?;
    let actual = proxy
        .set_power_on_lid_open(enabled)
        .await
        .map_err(|error| format!("Falha ao alterar a opção da tampa: {error}"))?;
    if actual != enabled {
        return Err(format!(
            "O firmware informou a opção da tampa como {}, após solicitar {}.",
            if actual { "ligada" } else { "desligada" },
            if enabled { "ligada" } else { "desligada" }
        ));
    }
    Ok(actual)
}

async fn apply_block_recording(blocked: bool) -> Result<bool, String> {
    let connection = Connection::system()
        .await
        .map_err(|error| format!("Não foi possível conectar ao serviço: {error}"))?;
    let proxy = BatteryControlProxy::new(&connection)
        .await
        .map_err(|error| format!("Não foi possível acessar o serviço: {error}"))?;
    let actual = proxy
        .set_block_recording(blocked)
        .await
        .map_err(|error| format!("Falha ao alterar o bloqueio de câmera e microfone: {error}"))?;
    if actual != blocked {
        return Err(
            "O firmware não confirmou o estado solicitado para câmera e microfone.".to_owned(),
        );
    }
    Ok(actual)
}

async fn apply_usb_charging(enabled: bool) -> Result<bool, String> {
    let connection = Connection::system()
        .await
        .map_err(|error| format!("Não foi possível conectar ao serviço: {error}"))?;
    let proxy = BatteryControlProxy::new(&connection)
        .await
        .map_err(|error| format!("Não foi possível acessar o serviço: {error}"))?;
    let actual = proxy
        .set_usb_charging(enabled)
        .await
        .map_err(|error| format!("Falha ao alterar o carregamento USB: {error}"))?;
    if actual != enabled {
        return Err("O firmware não confirmou o carregamento USB solicitado.".to_owned());
    }
    Ok(actual)
}

async fn apply_keyboard_backlight(brightness: u32) -> Result<u32, String> {
    let connection = Connection::system()
        .await
        .map_err(|error| format!("Não foi possível conectar ao serviço: {error}"))?;
    let proxy = BatteryControlProxy::new(&connection)
        .await
        .map_err(|error| format!("Não foi possível acessar o serviço: {error}"))?;
    let actual = proxy
        .set_keyboard_backlight(brightness)
        .await
        .map_err(|error| format!("Falha ao alterar a luz do teclado: {error}"))?;
    if actual != brightness {
        return Err(format!(
            "O sistema informou intensidade {actual} após solicitar {brightness}."
        ));
    }
    Ok(actual)
}

fn profile_icon_svg(status: &ProfileStatus) -> Option<&'static [u8]> {
    match status {
        ProfileStatus::Available(profiles) => match profiles.current.as_str() {
            "low-power" => Some(include_bytes!("../resources/icons/profile-low-power.svg")),
            "quiet" => Some(include_bytes!("../resources/icons/profile-quiet.svg")),
            "balanced" => Some(include_bytes!("../resources/icons/profile-balanced.svg")),
            "performance" => Some(include_bytes!("../resources/icons/profile-performance.svg")),
            _ => None,
        },
        ProfileStatus::Unavailable | ProfileStatus::Error(_) => None,
    }
}

fn profile_icon(status: &ProfileStatus) -> cosmic::widget::icon::Handle {
    match profile_icon_svg(status) {
        Some(svg) => widget::icon::from_svg_bytes(svg).symbolic(true),
        None => widget::icon::from_name("battery-symbolic")
            .symbolic(true)
            .size(24)
            .into(),
    }
}

fn diagnostic_section_title(language: Language, title: &str) -> String {
    match title {
        "Dispositivo" => text(language, "Dispositivo", "Device").to_owned(),
        "Energia" => text(language, "Energia", "Power").to_owned(),
        "Recursos do firmware" => {
            text(language, "Recursos do firmware", "Firmware features").to_owned()
        }
        "Bateria e teclado" => {
            text(language, "Bateria e teclado", "Battery and keyboard").to_owned()
        }
        _ => title.to_owned(),
    }
}

fn diagnostic_check_label(language: Language, label: &str) -> String {
    let translated = match label {
        "Dispositivos ACPI Samsung" => text(
            language,
            "Dispositivos ACPI Samsung",
            "Samsung ACPI devices",
        ),
        "Perfis de energia" => text(language, "Perfis de energia", "Power profiles"),
        "Perfil de energia atual" => {
            text(language, "Perfil de energia atual", "Current power profile")
        }
        "Ligar ao abrir a tampa" => text(
            language,
            "Ligar ao abrir a tampa",
            "Power on when lid opens",
        ),
        "Bloqueio de câmera e microfone" => text(
            language,
            "Bloqueio de câmera e microfone",
            "Camera and microphone block",
        ),
        "Carregamento USB" => text(language, "Carregamento USB", "USB charging"),
        "Baterias" => text(language, "Baterias", "Batteries"),
        "Luz do teclado (atual/máximo)" => text(
            language,
            "Luz do teclado (atual/máximo)",
            "Keyboard backlight (current/max)",
        ),
        _ => {
            if let Some(battery) = label
                .strip_prefix("Limite de carga (")
                .and_then(|label| label.strip_suffix(')'))
            {
                return format!(
                    "{} ({battery})",
                    text(language, "Limite de carga", "Charge limit")
                );
            }
            return label.to_owned();
        }
    };
    translated.to_owned()
}

fn diagnostic_value(language: Language, value: &str) -> String {
    if language == Language::PortugueseBrazil {
        return value.to_owned();
    }

    value
        .replace("driver não identificado", "driver not identified")
        .replace("atual:", "current:")
        .replace("opções:", "options:")
        .replace("Falha ao ler", "Failed to read")
        .replace("Falha ao listar", "Failed to list")
}

fn localize_error(language: Language, error: &str) -> String {
    if language == Language::PortugueseBrazil {
        return error.to_owned();
    }

    let mut translations = [
        (
            "O kernel não retornou perfis de energia válidos.",
            "The kernel returned no valid power profiles.",
        ),
        ("O perfil atual", "The current profile"),
        (
            "não está entre as opções anunciadas pelo kernel.",
            "is not among the profiles announced by the kernel.",
        ),
        (
            "Não foi possível conectar ao serviço",
            "Could not connect to the service",
        ),
        (
            "Não foi possível acessar o serviço",
            "Could not access the service",
        ),
        (
            "Falha ao consultar limite de carga",
            "Failed to read the charge limit",
        ),
        (
            "Falha ao consultar a opção de ligar ao abrir a tampa",
            "Failed to read the power-on-when-lid-opens setting",
        ),
        (
            "Falha ao consultar o bloqueio de câmera e microfone",
            "Failed to read the camera and microphone block setting",
        ),
        (
            "Falha ao consultar o carregamento USB",
            "Failed to read USB charging",
        ),
        (
            "Falha ao consultar a luz do teclado",
            "Failed to read keyboard backlight",
        ),
        (
            "Falha ao alterar o limite de carga",
            "Failed to change the charge limit",
        ),
        (
            "Falha ao alterar o perfil de energia",
            "Failed to change the power profile",
        ),
        (
            "Falha ao alterar a opção da tampa",
            "Failed to change the lid setting",
        ),
        (
            "Falha ao alterar o bloqueio de câmera e microfone",
            "Failed to change the camera and microphone block setting",
        ),
        (
            "Falha ao alterar o carregamento USB",
            "Failed to change USB charging",
        ),
        (
            "Falha ao alterar a luz do teclado",
            "Failed to change keyboard backlight",
        ),
        ("O firmware não oferece", "The firmware does not provide"),
        (
            "O firmware não oferece a opção de ligar ao abrir a tampa.",
            "The firmware does not provide the power-on-when-lid-opens setting.",
        ),
        (
            "O firmware não oferece o bloqueio de gravação.",
            "The firmware does not provide camera and microphone blocking.",
        ),
        (
            "O firmware não oferece a opção de carregamento USB.",
            "The firmware does not provide the USB charging setting.",
        ),
        (
            "O dispositivo não oferece controle da luz do teclado.",
            "This device does not provide keyboard backlight control.",
        ),
        (
            "O firmware não anunciou valores para",
            "The firmware did not announce values for",
        ),
        (
            "O firmware não permite alterar",
            "The firmware does not allow changing",
        ),
        ("O firmware não confirmou", "The firmware did not confirm"),
        (
            "O firmware não confirmou o estado solicitado para",
            "The firmware did not confirm the requested state for",
        ),
        ("para o estado solicitado.", "to the requested state."),
        ("ligar ao abrir a tampa", "power-on-when-lid-opens"),
        ("bloquear câmera e microfone", "block camera and microphone"),
        ("carregamento USB", "USB charging"),
        ("Valor inválido em", "Invalid value in"),
        ("O firmware informou", "The firmware reported"),
        (
            "A alteração solicitada não foi autorizada.",
            "The requested change was not authorized.",
        ),
        (
            "Não foi possível conectar ao PolicyKit",
            "Could not connect to PolicyKit",
        ),
        (
            "Falha na autorização PolicyKit",
            "PolicyKit authorization failed",
        ),
        (
            "Não foi possível identificar o solicitante",
            "Could not identify the requester",
        ),
        (
            "Preferência de idioma inválida",
            "Invalid language preference",
        ),
        ("HOME não está definido", "HOME is not set"),
        (
            "O kernel não anunciou perfis de energia.",
            "The kernel did not announce power profiles.",
        ),
        (
            "Perfil não anunciado pelo kernel",
            "Profile not announced by the kernel",
        ),
        ("Nome de bateria inválido", "Invalid battery name"),
        ("Valor de limite inválido", "Invalid charge limit"),
        (
            "Limite fora do intervalo aceito pelo kernel",
            "Charge limit is outside the kernel-supported range",
        ),
        (
            "A alteração foi enviada, mas não foi possível verificá-la",
            "The change was sent, but could not be verified",
        ),
        ("A bateria", "Battery"),
        ("não está mais disponível", "is no longer available"),
        ("O sistema informou", "The system reported"),
        ("após solicitar", "after requesting"),
        ("O kernel informou", "The kernel reported"),
        (
            "O perfil atual continuou como",
            "The current profile remained",
        ),
        (
            "Não foi possível confirmar o perfil aplicado.",
            "Could not confirm the applied profile.",
        ),
        (
            "O perfil foi alterado, mas não foi possível confirmá-lo",
            "The profile changed, but could not be confirmed",
        ),
        ("ligada", "enabled"),
        ("desligada", "disabled"),
        (
            "O firmware informou a opção da tampa como",
            "The firmware reported the lid setting as",
        ),
        (
            "O controle da luz do teclado desapareceu.",
            "The keyboard backlight control disappeared.",
        ),
        (
            "O sistema informou intensidade",
            "The system reported brightness",
        ),
        (
            "Intensidade de luz do teclado inválida",
            "Invalid keyboard backlight brightness",
        ),
        (
            "A intensidade deve estar entre",
            "Brightness must be between",
        ),
        (
            "O valor deve estar entre 80 e 95, ou ser 100 para desativar",
            "Value must be between 80 and 95, or 100 to disable",
        ),
        (
            "Não foi possível listar baterias",
            "Could not list batteries",
        ),
        ("Falha ao ler", "Failed to read"),
        ("Falha ao listar", "Failed to list"),
        ("Valor inesperado para", "Unexpected value for"),
        ("deixou de estar disponível", "is no longer available"),
        ("O limite foi alterado para", "The limit was changed to"),
        (
            "Valor de limite não permitido",
            "Unsupported charge limit value",
        ),
        (
            "A intensidade deve estar entre 0 e",
            "Brightness must be between 0 and",
        ),
        (
            "mas a bateria deixou de aparecer no serviço.",
            "but the battery is no longer reported by the service.",
        ),
    ];
    translations.sort_by(|(left, _), (right, _)| right.len().cmp(&left.len()));
    translations
        .into_iter()
        .fold(error.to_owned(), |message, (source, target)| {
            message.replace(source, target)
        })
}

#[derive(Default)]
pub struct AppModel {
    core: cosmic::Core,
    popup: Option<Id>,
    context_menu_open: bool,
    pending_popup: Option<bool>,
    show_diagnostics: bool,
    diagnostics_loading: bool,
    diagnostic_report: Option<DiagnosticReport>,
    language: Language,
    language_preference: LanguagePreference,
    language_error: Option<String>,
    profile_status: ProfileStatus,
    profile_applying: bool,
    profile_error: Option<String>,
    lid_open_status: LidOpenStatus,
    lid_open_applying: bool,
    lid_open_error: Option<String>,
    block_recording_status: BlockRecordingStatus,
    block_recording_applying: bool,
    block_recording_error: Option<String>,
    usb_charging_status: UsbChargingStatus,
    usb_charging_applying: bool,
    usb_charging_error: Option<String>,
    keyboard_backlight_status: KeyboardBacklightStatus,
    keyboard_backlight_error: Option<String>,
    battery_status: BatteryStatus,
    battery_error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    TogglePopup,
    PopupClosed(Id),
    OpenControls,
    OpenDiagnostics,
    ContextMenuOpened,
    ContextMenuClosed,
    Surface(cosmic::surface::Action<Message>),
    LanguagePreferenceSelected(LanguagePreference),
    HideDiagnostics,
    RefreshDiagnostics,
    DiagnosticsRefreshed(DiagnosticReport),
    RefreshSystemStatus,
    ProfileSelected(Option<String>),
    ProfileApplied(String, Result<String, String>),
    LidOpenSettingChanged(bool),
    LidOpenSettingApplied(bool, Result<bool, String>),
    LidOpenStatusRefreshed(LidOpenStatus),
    BlockRecordingChanged(bool),
    BlockRecordingApplied(bool, Result<bool, String>),
    BlockRecordingStatusRefreshed(BlockRecordingStatus),
    UsbChargingChanged(bool),
    UsbChargingApplied(bool, Result<bool, String>),
    UsbChargingStatusRefreshed(UsbChargingStatus),
    KeyboardBacklightBrightnessChanged(u32),
    ApplyKeyboardBacklight(u32),
    KeyboardBacklightApplied(u32, Result<u32, String>),
    KeyboardBacklightStatusRefreshed(KeyboardBacklightStatus),
    BatteryStatusRefreshed(BatteryStatus),
    ChargeLimitPercentChanged(String, u8),
    ChargeLimitDisabledChanged(String, bool),
    ApplyChargeLimit(String, u8),
    ChargeLimitApplied(String, Result<u8, String>),
}

impl cosmic::Application for AppModel {
    type Executor = cosmic::executor::Default;
    type Flags = ();
    type Message = Message;

    const APP_ID: &'static str = "io.github.samsung-linux-control";

    fn core(&self) -> &cosmic::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::Core {
        &mut self.core
    }

    fn init(
        core: cosmic::Core,
        _flags: Self::Flags,
    ) -> (Self, Task<cosmic::Action<Self::Message>>) {
        let (language_preference, language_error) = match load_preference() {
            Ok(preference) => (preference, None),
            Err(error) => (
                LanguagePreference::System,
                Some(format!(
                    "{}: {error}",
                    text(
                        samsung_linux_control::i18n::system_language(),
                        "Não foi possível carregar a preferência de idioma",
                        "Could not load the language preference"
                    )
                )),
            ),
        };
        let language = language_preference.language();
        (
            Self {
                core,
                language,
                language_preference,
                language_error,
                ..Self::default()
            },
            Task::none(),
        )
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let icon_button = self
            .core
            .applet
            .icon_button_from_handle(profile_icon(&self.profile_status))
            .on_press(Message::TogglePopup);
        let context_menu = widget::context_menu(
            icon_button,
            Some(cosmic::widget::menu::items(
                &HashMap::new(),
                vec![
                    cosmic::widget::menu::Item::Button(
                        text(self.language, "Configurações", "Settings"),
                        None,
                        AppletMenuAction::OpenControls,
                    ),
                    cosmic::widget::menu::Item::Button(
                        text(
                            self.language,
                            "Diagnóstico do dispositivo",
                            "Device diagnostics",
                        ),
                        None,
                        AppletMenuAction::OpenDiagnostics,
                    ),
                    cosmic::widget::menu::Item::Divider,
                    cosmic::widget::menu::Item::CheckBox(
                        text(
                            self.language,
                            "Idioma: Padrão do sistema",
                            "Language: System default",
                        ),
                        None,
                        self.language_preference == LanguagePreference::System,
                        AppletMenuAction::UseSystemLanguage,
                    ),
                    cosmic::widget::menu::Item::CheckBox(
                        text(
                            self.language,
                            "Idioma: Português (Brasil)",
                            "Language: Portuguese (Brazil)",
                        ),
                        None,
                        self.language_preference == LanguagePreference::PortugueseBrazil,
                        AppletMenuAction::UsePortuguese,
                    ),
                    cosmic::widget::menu::Item::CheckBox(
                        text(self.language, "Idioma: Inglês", "Language: English"),
                        None,
                        self.language_preference == LanguagePreference::English,
                        AppletMenuAction::UseEnglish,
                    ),
                ],
            )),
        )
        .window_id(self.core.main_window_id().unwrap_or(Id::NONE))
        .on_surface_action(Message::Surface)
        .on_open(Message::ContextMenuOpened)
        .on_close(Message::ContextMenuClosed);
        let context_menu_open = self.context_menu_open;

        self.core
            .applet
            .applet_tooltip(
                context_menu,
                text(
                    self.language,
                    "Controles do Samsung Galaxy Book",
                    "Samsung Galaxy Book controls",
                ),
                self.popup.is_some() || context_menu_open,
                Message::Surface,
                None,
            )
            .into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        if self.show_diagnostics {
            let controls = widget::Row::new()
                .spacing(8)
                .push(
                    widget::button::standard(text(self.language, "Voltar", "Back"))
                        .on_press(Message::HideDiagnostics),
                )
                .push(
                    widget::button::standard(text(self.language, "Atualizar", "Refresh"))
                        .on_press(Message::RefreshDiagnostics),
                );
            let mut diagnostic_content = widget::list_column().add(widget::settings::item(
                text(self.language, "Diagnóstico", "Diagnostics"),
                controls,
            ));

            if self.diagnostics_loading {
                diagnostic_content = diagnostic_content.add(widget::text(text(
                    self.language,
                    "Consultando recursos…",
                    "Checking device capabilities…",
                )));
            } else if let Some(report) = &self.diagnostic_report {
                for section in &report.sections {
                    diagnostic_content = diagnostic_content.add(widget::text(
                        diagnostic_section_title(self.language, &section.title),
                    ));
                    for check in &section.checks {
                        let value = match &check.status {
                            CheckStatus::Available(value) => format!(
                                "{} — {}",
                                text(self.language, "Disponível", "Available"),
                                diagnostic_value(self.language, value)
                            ),
                            CheckStatus::Unavailable => {
                                text(self.language, "Não disponível", "Unavailable").to_owned()
                            }
                            CheckStatus::Error(error) => format!(
                                "{}: {}",
                                text(self.language, "Erro", "Error"),
                                localize_error(self.language, error)
                            ),
                        };
                        diagnostic_content = diagnostic_content.add(widget::settings::item(
                            diagnostic_check_label(self.language, &check.label),
                            widget::text(value),
                        ));
                    }
                }
            }
            if let Some(error) = &self.language_error {
                diagnostic_content = diagnostic_content.add(widget::settings::item(
                    text(self.language, "Idioma", "Language"),
                    widget::text(localize_error(self.language, error)),
                ));
            }

            return self.core.applet.popup_container(diagnostic_content).into();
        }

        let mut content = match &self.profile_status {
            ProfileStatus::Available(profiles) => {
                let selected = profiles
                    .choices
                    .iter()
                    .position(|choice| choice == &profiles.current);
                let choices = profiles.choices.clone();
                let choices_for_message = choices.clone();
                let control: Element<'_, Message> = if self.profile_applying {
                    widget::text(text(self.language, "Aplicando...", "Applying...")).into()
                } else {
                    widget::dropdown::dropdown(choices, selected, move |index| {
                        Message::ProfileSelected(choices_for_message.get(index).cloned())
                    })
                    .width(Length::Fixed(140.0))
                    .into()
                };
                SettingsList::new().push(widget::settings::item(
                    text(self.language, "Perfil de energia", "Power profile"),
                    control,
                ))
            }
            ProfileStatus::Unavailable => SettingsList::new().push(widget::settings::item(
                text(self.language, "Perfis de energia", "Power profiles"),
                widget::text(text(
                    self.language,
                    "Não disponíveis neste sistema",
                    "Not available on this system",
                )),
            )),
            ProfileStatus::Error(error) => SettingsList::new().push(widget::settings::item(
                text(
                    self.language,
                    "Erro ao consultar perfis",
                    "Error reading profiles",
                ),
                widget::text(localize_error(self.language, error)),
            )),
        };

        if let Some(error) = &self.profile_error {
            content = content.push(widget::settings::item(
                text(
                    self.language,
                    "Falha ao alterar perfil",
                    "Could not change profile",
                ),
                widget::text(localize_error(self.language, error)),
            ));
        }

        let mut toggle_tiles = Vec::<Element<'static, Message>>::new();
        if let LidOpenStatus::Available(enabled) = &self.lid_open_status {
            let enabled = *enabled;
            toggle_tiles.push(toggle_tile(
                self.language,
                text(
                    self.language,
                    "Ligar ao abrir a tampa",
                    "Power on when lid opens",
                )
                .to_owned(),
                enabled,
                self.lid_open_applying,
                "computer-symbolic",
                Message::LidOpenSettingChanged(!enabled),
            ));
        }
        if let BlockRecordingStatus::Available(blocked) = &self.block_recording_status {
            let blocked = *blocked;
            toggle_tiles.push(toggle_tile(
                self.language,
                text(
                    self.language,
                    "Bloquear câmera e microfone",
                    "Block camera and microphone",
                )
                .to_owned(),
                blocked,
                self.block_recording_applying,
                "camera-web-symbolic",
                Message::BlockRecordingChanged(!blocked),
            ));
        }
        if let UsbChargingStatus::Available(enabled) = &self.usb_charging_status {
            let enabled = *enabled;
            toggle_tiles.push(toggle_tile(
                self.language,
                text(self.language, "Carregamento USB", "USB charging").to_owned(),
                enabled,
                self.usb_charging_applying,
                "drive-harddisk-usb-symbolic",
                Message::UsbChargingChanged(!enabled),
            ));
        }
        if let BatteryStatus::Available(limits) = &self.battery_status {
            for limit in limits {
                let battery = limit.name.clone();
                let active = !limit.disabled;
                let tile = toggle_tile(
                    self.language,
                    charge_limit_tile_label(limit.percent, self.language),
                    active,
                    limit.applying,
                    "battery-symbolic",
                    Message::ChargeLimitDisabledChanged(battery.clone(), active),
                );
                toggle_tiles.push(
                    widget::tooltip(
                        tile,
                        widget::text(format!(
                            "{}: {battery}",
                            text(self.language, "Bateria", "Battery")
                        )),
                        widget::tooltip::Position::Top,
                    )
                    .into(),
                );
            }
        }

        let mut toggle_tiles = toggle_tiles.into_iter();
        while let Some(first) = toggle_tiles.next() {
            let row = if let Some(second) = toggle_tiles.next() {
                widget::Row::new()
                    .spacing(8)
                    .width(Length::Fill)
                    .push(first)
                    .push(second)
            } else {
                widget::Row::new()
                    .spacing(8)
                    .width(Length::Fill)
                    .push(first)
                    .push(widget::space::horizontal())
            };
            content = content.push(row);
        }

        match &self.lid_open_status {
            LidOpenStatus::Available(_) => {}
            LidOpenStatus::Unavailable => {}
            LidOpenStatus::Error(error) => {
                content = content.push(widget::settings::item(
                    text(
                        self.language,
                        "Erro ao consultar opção da tampa",
                        "Error reading lid setting",
                    ),
                    widget::text(localize_error(self.language, error)),
                ));
            }
        }

        if let Some(error) = &self.lid_open_error {
            content = content.push(widget::settings::item(
                text(
                    self.language,
                    "Falha ao alterar opção da tampa",
                    "Could not change lid setting",
                ),
                widget::text(localize_error(self.language, error)),
            ));
        }

        match &self.block_recording_status {
            BlockRecordingStatus::Available(_) => {}
            BlockRecordingStatus::Unavailable => {}
            BlockRecordingStatus::Error(error) => {
                content = content.push(widget::settings::item(
                    text(
                        self.language,
                        "Erro ao consultar bloqueio de gravação",
                        "Error reading camera and microphone setting",
                    ),
                    widget::text(localize_error(self.language, error)),
                ));
            }
        }

        if let Some(error) = &self.block_recording_error {
            content = content.push(widget::settings::item(
                text(
                    self.language,
                    "Falha ao alterar bloqueio de gravação",
                    "Could not change camera and microphone setting",
                ),
                widget::text(localize_error(self.language, error)),
            ));
        }

        match &self.usb_charging_status {
            UsbChargingStatus::Available(_) => {}
            UsbChargingStatus::Unavailable => {}
            UsbChargingStatus::Error(error) => {
                content = content.push(widget::settings::item(
                    text(
                        self.language,
                        "Erro ao consultar carregamento USB",
                        "Error reading USB charging setting",
                    ),
                    widget::text(localize_error(self.language, error)),
                ));
            }
        }

        if let Some(error) = &self.usb_charging_error {
            content = content.push(widget::settings::item(
                text(
                    self.language,
                    "Falha ao alterar carregamento USB",
                    "Could not change USB charging setting",
                ),
                widget::text(localize_error(self.language, error)),
            ));
        }

        match &self.keyboard_backlight_status {
            KeyboardBacklightStatus::Available(backlight) => {
                let selected = backlight.selected;
                let slider =
                    widget::slider(0.0..=backlight.max as f32, selected as f32, move |value| {
                        Message::KeyboardBacklightBrightnessChanged(value.round() as u32)
                    })
                    .step(1.0_f32)
                    .width(Length::Fill)
                    .class(slider_class(backlight.applying));
                let button = if backlight.applying {
                    widget::button::standard(text(self.language, "Aplicando...", "Applying..."))
                } else if backlight.selected != backlight.current {
                    widget::button::standard(text(self.language, "Aplicar", "Apply"))
                        .on_press(Message::ApplyKeyboardBacklight(backlight.selected))
                } else {
                    widget::button::standard(text(self.language, "Sem alterações", "No changes"))
                };
                let controls = widget::Column::new()
                    .spacing(4)
                    .width(Length::Fill)
                    .push(widget::settings::item(
                        text(self.language, "Luz do teclado", "Keyboard backlight"),
                        widget::text(format!("{}/{}", backlight.selected, backlight.max)),
                    ))
                    .push(widget::Row::new().width(Length::Fill).push(slider))
                    .push(widget::settings::item(
                        text(self.language, "Intensidade", "Brightness"),
                        button,
                    ));
                content = content.push(controls);
            }
            KeyboardBacklightStatus::Unavailable => {}
            KeyboardBacklightStatus::Error(error) => {
                content = content.push(widget::settings::item(
                    text(
                        self.language,
                        "Erro ao consultar luz do teclado",
                        "Error reading keyboard backlight",
                    ),
                    widget::text(localize_error(self.language, error)),
                ));
            }
        }

        if let Some(error) = &self.keyboard_backlight_error {
            content = content.push(widget::settings::item(
                text(
                    self.language,
                    "Falha ao alterar luz do teclado",
                    "Could not change keyboard backlight",
                ),
                widget::text(localize_error(self.language, error)),
            ));
        }

        match &self.battery_status {
            BatteryStatus::Available(limits) => {
                for limit in limits {
                    let battery = limit.name.clone();
                    let slider = widget::slider(
                        80.0..=95.0,
                        f32::from(limit.selected_percent),
                        move |value| {
                            Message::ChargeLimitPercentChanged(battery.clone(), value.round() as u8)
                        },
                    )
                    .step(1.0_f32)
                    .width(Length::Fill)
                    .class(charge_limit_slider_class(limit.disabled));

                    let scale_labels = widget::Row::new()
                        .align_y(cosmic::iced::Alignment::Center)
                        .width(Length::Fill)
                        .push(widget::text("80%"))
                        .push(widget::space().width(Length::Fill))
                        .push(widget::text("85%"))
                        .push(widget::space().width(Length::Fill))
                        .push(widget::text("90%"))
                        .push(widget::space().width(Length::Fill))
                        .push(widget::text("95%"));
                    let marker = || {
                        widget::container(widget::space())
                            .width(Length::Fixed(5.0))
                            .height(Length::Fixed(5.0))
                            .class(cosmic::theme::Container::custom(|theme| {
                                cosmic::iced::widget::container::Style {
                                    background: Some(cosmic::iced::Background::Color(
                                        theme.cosmic().palette.neutral_5.into(),
                                    )),
                                    border: cosmic::iced::Border {
                                        radius: 3.0.into(),
                                        ..Default::default()
                                    },
                                    ..Default::default()
                                }
                            }))
                    };
                    let scale_markers = widget::Row::new()
                        .align_y(cosmic::iced::Alignment::Center)
                        .width(Length::Fill)
                        .push(marker())
                        .push(widget::space().width(Length::Fill))
                        .push(marker())
                        .push(widget::space().width(Length::Fill))
                        .push(marker())
                        .push(widget::space().width(Length::Fill))
                        .push(marker());
                    let slider = cosmic::iced::widget::Stack::new()
                        .push(slider)
                        .push(
                            widget::container(scale_markers)
                                .width(Length::Fill)
                                .height(Length::Fill)
                                .align_y(cosmic::iced::alignment::Vertical::Center),
                        )
                        .width(Length::Fill)
                        .height(Length::Fixed(26.0));
                    let controls = widget::Column::new()
                        .spacing(2)
                        .width(Length::Fill)
                        .push(slider)
                        .push(widget::container(scale_labels).width(Length::Fill));
                    content = content.push(controls);

                    let target = if limit.disabled {
                        100
                    } else {
                        limit.selected_percent
                    };
                    let button = if limit.applying {
                        widget::button::standard(text(self.language, "Aplicando...", "Applying..."))
                    } else if target != limit.percent {
                        widget::button::standard(text(self.language, "Aplicar", "Apply"))
                            .on_press(Message::ApplyChargeLimit(limit.name.clone(), target))
                    } else {
                        widget::button::standard(text(
                            self.language,
                            "Sem alterações",
                            "No changes",
                        ))
                    };
                    content = content.push(widget::settings::item(
                        text(self.language, "Alteração", "Apply changes"),
                        button,
                    ));
                }
            }
            BatteryStatus::Unavailable => {
                content = content.push(widget::settings::item(
                    text(self.language, "Limite de carga", "Charge limit"),
                    widget::text(text(
                        self.language,
                        "Não disponível neste sistema",
                        "Not available on this system",
                    )),
                ));
            }
            BatteryStatus::Error(error) => {
                content = content.push(widget::settings::item(
                    text(
                        self.language,
                        "Erro ao consultar limite de carga",
                        "Error reading charge limit",
                    ),
                    widget::text(localize_error(self.language, error)),
                ));
            }
        }

        if let Some(error) = &self.battery_error {
            content = content.push(widget::settings::item(
                text(
                    self.language,
                    "Falha ao alterar limite",
                    "Could not change charge limit",
                ),
                widget::text(localize_error(self.language, error)),
            ));
        }
        if let Some(error) = &self.language_error {
            content = content.push(widget::settings::item(
                text(self.language, "Idioma", "Language"),
                widget::text(localize_error(self.language, error)),
            ));
        }

        self.core
            .applet
            .popup_container(content.into_element())
            .into()
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        cosmic::iced::time::every(Duration::from_secs(2)).map(|_| Message::RefreshSystemStatus)
    }

    fn update(&mut self, message: Self::Message) -> Task<cosmic::Action<Self::Message>> {
        match message {
            Message::TogglePopup => {
                if let Some(popup) = self.popup.take() {
                    self.show_diagnostics = false;
                    return destroy_popup(popup);
                }

                self.open_popup(false)
            }
            Message::OpenControls => self.select_popup_page(false),
            Message::OpenDiagnostics => self.select_popup_page(true),
            Message::ContextMenuOpened => {
                self.context_menu_open = true;
                Task::none()
            }
            Message::ContextMenuClosed => {
                self.context_menu_open = false;
                match self.pending_popup.take() {
                    Some(show_diagnostics) if self.popup.is_none() => {
                        self.open_popup(show_diagnostics)
                    }
                    Some(show_diagnostics) => {
                        self.show_diagnostics = show_diagnostics;
                        Task::none()
                    }
                    None => Task::none(),
                }
            }
            Message::Surface(action) => cosmic::task::message(cosmic::Action::Surface(action)),
            Message::LanguagePreferenceSelected(preference) => {
                self.language_preference = preference;
                self.language = preference.language();
                self.language_error = save_preference(preference).err().map(|error| {
                    format!(
                        "{}: {error}",
                        text(
                            self.language,
                            "Não foi possível salvar a preferência de idioma",
                            "Could not save the language preference"
                        )
                    )
                });
                Task::none()
            }
            Message::HideDiagnostics => {
                self.show_diagnostics = false;
                Task::none()
            }
            Message::RefreshDiagnostics => {
                self.diagnostics_loading = true;
                Task::perform(async { collect_diagnostics() }, |report| {
                    cosmic::Action::App(Message::DiagnosticsRefreshed(report))
                })
            }
            Message::DiagnosticsRefreshed(report) => {
                self.diagnostic_report = Some(report);
                self.diagnostics_loading = false;
                Task::none()
            }
            Message::RefreshSystemStatus => {
                let updated_profiles = read_profile_status();
                if self.profile_status != updated_profiles {
                    self.profile_status = updated_profiles;
                }
                if self.popup.is_some() {
                    Task::batch([
                        Task::perform(read_battery_status(), |status| {
                            cosmic::Action::App(Message::BatteryStatusRefreshed(status))
                        }),
                        Task::perform(read_lid_open_status(), |status| {
                            cosmic::Action::App(Message::LidOpenStatusRefreshed(status))
                        }),
                        Task::perform(read_block_recording_status(), |status| {
                            cosmic::Action::App(Message::BlockRecordingStatusRefreshed(status))
                        }),
                        Task::perform(read_usb_charging_status(), |status| {
                            cosmic::Action::App(Message::UsbChargingStatusRefreshed(status))
                        }),
                        Task::perform(read_keyboard_backlight_status(), |status| {
                            cosmic::Action::App(Message::KeyboardBacklightStatusRefreshed(status))
                        }),
                    ])
                } else {
                    Task::none()
                }
            }
            Message::ProfileSelected(Some(profile)) => {
                if self.profile_applying {
                    return Task::none();
                }
                let ProfileStatus::Available(profiles) = &self.profile_status else {
                    return Task::none();
                };
                if !profiles.choices.contains(&profile) {
                    self.profile_error =
                        Some(format!("O perfil '{profile}' não está mais disponível."));
                    return Task::none();
                }
                if profiles.current == profile {
                    return Task::none();
                }

                self.profile_applying = true;
                self.profile_error = None;
                Task::perform(apply_platform_profile(profile.clone()), move |result| {
                    cosmic::Action::App(Message::ProfileApplied(profile, result))
                })
            }
            Message::ProfileSelected(None) => Task::none(),
            Message::ProfileApplied(profile, result) => {
                self.profile_applying = false;
                self.profile_status = read_profile_status();
                self.profile_error = match result {
                    Err(error) => Some(error),
                    Ok(actual) if actual != profile => Some(format!(
                        "O kernel informou '{actual}' após solicitar '{profile}'."
                    )),
                    Ok(_) => match &self.profile_status {
                        ProfileStatus::Available(profiles) if profiles.current == profile => None,
                        ProfileStatus::Available(profiles) => Some(format!(
                            "O perfil atual continuou como '{}' após solicitar '{profile}'.",
                            profiles.current
                        )),
                        ProfileStatus::Unavailable => {
                            Some("Não foi possível confirmar o perfil aplicado.".to_owned())
                        }
                        ProfileStatus::Error(error) => Some(format!(
                            "O perfil foi alterado, mas não foi possível confirmá-lo: {error}"
                        )),
                    },
                };
                Task::none()
            }
            Message::LidOpenSettingChanged(enabled) => {
                if self.lid_open_applying {
                    return Task::none();
                }
                let LidOpenStatus::Available(current) = self.lid_open_status else {
                    return Task::none();
                };
                if current == enabled {
                    return Task::none();
                }

                self.lid_open_applying = true;
                self.lid_open_error = None;
                Task::perform(apply_power_on_lid_open(enabled), move |result| {
                    cosmic::Action::App(Message::LidOpenSettingApplied(enabled, result))
                })
            }
            Message::LidOpenSettingApplied(requested, result) => {
                self.lid_open_applying = false;
                match result {
                    Ok(actual) if actual == requested => {
                        self.lid_open_status = LidOpenStatus::Available(actual);
                        self.lid_open_error = None;
                    }
                    Ok(actual) => {
                        self.lid_open_status = LidOpenStatus::Available(actual);
                        self.lid_open_error = Some(format!(
                            "O firmware informou a opção da tampa como {}, após solicitar {}.",
                            if actual { "ligada" } else { "desligada" },
                            if requested { "ligada" } else { "desligada" }
                        ));
                    }
                    Err(error) => self.lid_open_error = Some(error),
                }
                Task::none()
            }
            Message::LidOpenStatusRefreshed(status) => {
                self.lid_open_status = status;
                Task::none()
            }
            Message::BlockRecordingChanged(blocked) => {
                if self.block_recording_applying {
                    return Task::none();
                }
                let BlockRecordingStatus::Available(current) = &self.block_recording_status else {
                    return Task::none();
                };
                if *current == blocked {
                    return Task::none();
                }

                self.block_recording_applying = true;
                self.block_recording_error = None;
                Task::perform(apply_block_recording(blocked), move |result| {
                    cosmic::Action::App(Message::BlockRecordingApplied(blocked, result))
                })
            }
            Message::BlockRecordingApplied(requested, result) => {
                self.block_recording_applying = false;
                match result {
                    Ok(actual) if actual == requested => {
                        self.block_recording_status = BlockRecordingStatus::Available(actual);
                        self.block_recording_error = None;
                    }
                    Ok(actual) => {
                        self.block_recording_status = BlockRecordingStatus::Available(actual);
                        self.block_recording_error = Some(
                            "O firmware não confirmou o estado solicitado para câmera e microfone."
                                .to_owned(),
                        );
                    }
                    Err(error) => self.block_recording_error = Some(error),
                }
                Task::none()
            }
            Message::BlockRecordingStatusRefreshed(status) => {
                self.block_recording_status = status;
                Task::none()
            }
            Message::UsbChargingChanged(enabled) => {
                if self.usb_charging_applying {
                    return Task::none();
                }
                let UsbChargingStatus::Available(current) = &self.usb_charging_status else {
                    return Task::none();
                };
                if *current == enabled {
                    return Task::none();
                }

                self.usb_charging_applying = true;
                self.usb_charging_error = None;
                Task::perform(apply_usb_charging(enabled), move |result| {
                    cosmic::Action::App(Message::UsbChargingApplied(enabled, result))
                })
            }
            Message::UsbChargingApplied(requested, result) => {
                self.usb_charging_applying = false;
                match result {
                    Ok(actual) if actual == requested => {
                        self.usb_charging_status = UsbChargingStatus::Available(actual);
                        self.usb_charging_error = None;
                    }
                    Ok(actual) => {
                        self.usb_charging_status = UsbChargingStatus::Available(actual);
                        self.usb_charging_error = Some(
                            "O firmware não confirmou o carregamento USB solicitado.".to_owned(),
                        );
                    }
                    Err(error) => self.usb_charging_error = Some(error),
                }
                Task::none()
            }
            Message::UsbChargingStatusRefreshed(status) => {
                self.usb_charging_status = status;
                Task::none()
            }
            Message::KeyboardBacklightBrightnessChanged(brightness) => {
                if let KeyboardBacklightStatus::Available(backlight) =
                    &mut self.keyboard_backlight_status
                {
                    update_selected_keyboard_brightness(backlight, brightness);
                }
                Task::none()
            }
            Message::ApplyKeyboardBacklight(brightness) => {
                let KeyboardBacklightStatus::Available(backlight) =
                    &mut self.keyboard_backlight_status
                else {
                    return Task::none();
                };
                if backlight.applying || backlight.selected != brightness {
                    return Task::none();
                }
                if backlight.current == brightness {
                    return Task::none();
                }

                backlight.applying = true;
                self.keyboard_backlight_error = None;
                Task::perform(apply_keyboard_backlight(brightness), move |result| {
                    cosmic::Action::App(Message::KeyboardBacklightApplied(brightness, result))
                })
            }
            Message::KeyboardBacklightApplied(requested, result) => {
                match result {
                    Ok(actual) => {
                        if let KeyboardBacklightStatus::Available(backlight) =
                            &mut self.keyboard_backlight_status
                        {
                            backlight.applying = false;
                            backlight.current = actual;
                            backlight.selected = actual;
                        }
                        self.keyboard_backlight_error = if actual == requested {
                            None
                        } else {
                            Some(format!(
                                "O sistema informou intensidade {actual} após solicitar {requested}."
                            ))
                        };
                    }
                    Err(error) => {
                        if let KeyboardBacklightStatus::Available(backlight) =
                            &mut self.keyboard_backlight_status
                        {
                            backlight.applying = false;
                        }
                        self.keyboard_backlight_error = Some(error);
                    }
                }
                Task::none()
            }
            Message::KeyboardBacklightStatusRefreshed(status) => {
                self.keyboard_backlight_status =
                    preserve_keyboard_backlight_selection(&self.keyboard_backlight_status, status);
                Task::none()
            }
            Message::BatteryStatusRefreshed(status) => {
                self.battery_status = preserve_battery_selection(&self.battery_status, status);
                Task::none()
            }
            Message::ChargeLimitPercentChanged(battery, percent) => {
                if let BatteryStatus::Available(limits) = &mut self.battery_status {
                    if let Some(limit) = limits.iter_mut().find(|limit| limit.name == battery) {
                        update_selected_percent(limit, percent);
                    }
                }
                Task::none()
            }
            Message::ChargeLimitDisabledChanged(battery, disabled) => {
                if let BatteryStatus::Available(limits) = &mut self.battery_status {
                    if let Some(limit) = limits.iter_mut().find(|limit| limit.name == battery) {
                        limit.disabled = disabled;
                    }
                }
                Task::none()
            }
            Message::ApplyChargeLimit(battery, percent) => {
                let Some(limit) = self.battery_status.available_limit_mut(&battery) else {
                    self.battery_error =
                        Some(format!("A bateria {battery} não está mais disponível."));
                    return Task::none();
                };
                if limit.applying {
                    return Task::none();
                }
                limit.applying = true;
                self.battery_error = None;
                Task::perform(
                    apply_battery_limit(battery.clone(), percent),
                    move |result| cosmic::Action::App(Message::ChargeLimitApplied(battery, result)),
                )
            }
            Message::ChargeLimitApplied(battery, result) => {
                let mut error = None;
                if let Some(limit) = self.battery_status.available_limit_mut(&battery) {
                    limit.applying = false;
                    match result {
                        Ok(percent) => {
                            limit.percent = percent;
                            limit.selected_percent = percent.clamp(80, 95);
                            limit.disabled = percent == 100;
                        }
                        Err(message) => error = Some(message),
                    }
                } else {
                    error = Some(match result {
                        Ok(percent) => format!(
                            "O limite foi alterado para {percent}%, mas a bateria deixou de aparecer no serviço."
                        ),
                        Err(message) => message,
                    });
                }
                self.battery_error = error;
                Task::none()
            }
            Message::PopupClosed(id) => {
                if self.popup.as_ref() == Some(&id) {
                    self.popup = None;
                    self.show_diagnostics = false;
                }
                Task::none()
            }
        }
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AppletMenuAction {
    OpenControls,
    OpenDiagnostics,
    UseSystemLanguage,
    UsePortuguese,
    UseEnglish,
}

impl cosmic::widget::menu::Action for AppletMenuAction {
    type Message = Message;

    fn message(&self) -> Self::Message {
        match self {
            Self::OpenControls => Message::OpenControls,
            Self::OpenDiagnostics => Message::OpenDiagnostics,
            Self::UseSystemLanguage => {
                Message::LanguagePreferenceSelected(LanguagePreference::System)
            }
            Self::UsePortuguese => {
                Message::LanguagePreferenceSelected(LanguagePreference::PortugueseBrazil)
            }
            Self::UseEnglish => Message::LanguagePreferenceSelected(LanguagePreference::English),
        }
    }
}

impl AppModel {
    fn select_popup_page(&mut self, show_diagnostics: bool) -> Task<cosmic::Action<Message>> {
        if self.context_menu_open {
            self.pending_popup = Some(show_diagnostics);
            return Task::none();
        }

        if self.popup.is_some() {
            self.show_diagnostics = show_diagnostics;
            Task::none()
        } else {
            self.open_popup(show_diagnostics)
        }
    }

    fn open_popup(&mut self, show_diagnostics: bool) -> Task<cosmic::Action<Message>> {
        self.profile_status = read_profile_status();
        self.show_diagnostics = show_diagnostics;
        self.diagnostics_loading = true;

        let popup = Id::unique();
        self.popup = Some(popup);
        let mut settings = self.core.applet.get_popup_settings(
            self.core.main_window_id().unwrap(),
            popup,
            None,
            None,
            None,
        );
        settings.positioner.size_limits = Limits::NONE
            .max_width(420.0)
            .min_width(380.0)
            .min_height(100.0)
            .max_height(400.0);

        Task::batch([
            get_popup(settings),
            Task::perform(async { collect_diagnostics() }, |report| {
                cosmic::Action::App(Message::DiagnosticsRefreshed(report))
            }),
            Task::perform(read_battery_status(), |status| {
                cosmic::Action::App(Message::BatteryStatusRefreshed(status))
            }),
            Task::perform(read_lid_open_status(), |status| {
                cosmic::Action::App(Message::LidOpenStatusRefreshed(status))
            }),
            Task::perform(read_block_recording_status(), |status| {
                cosmic::Action::App(Message::BlockRecordingStatusRefreshed(status))
            }),
            Task::perform(read_usb_charging_status(), |status| {
                cosmic::Action::App(Message::UsbChargingStatusRefreshed(status))
            }),
            Task::perform(read_keyboard_backlight_status(), |status| {
                cosmic::Action::App(Message::KeyboardBacklightStatusRefreshed(status))
            }),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BatteryLimit, BatteryStatus, KeyboardBacklight, KeyboardBacklightStatus, Language,
        ProfileStatus, charge_limit_tile_label, diagnostic_check_label, diagnostic_section_title,
        localize_error, parse_keyboard_backlight, parse_profile_info, preserve_battery_selection,
        preserve_keyboard_backlight_selection, profile_icon_svg,
        update_selected_keyboard_brightness, update_selected_percent,
    };

    #[test]
    fn keeps_all_kernel_profiles_and_current_selection() {
        let profiles = parse_profile_info("low-power quiet balanced performance\n", "balanced\n")
            .expect("valid kernel profile data");

        assert_eq!(
            profiles.choices,
            ["low-power", "quiet", "balanced", "performance"]
        );
        assert_eq!(profiles.current, "balanced");
    }

    #[test]
    fn rejects_a_current_profile_not_announced_by_kernel() {
        let result = parse_profile_info("quiet balanced\n", "performance\n");

        assert!(result.is_err());
    }

    #[test]
    fn maps_each_supported_profile_to_a_distinct_speedometer() {
        let mut icons = Vec::new();

        for profile in ["low-power", "quiet", "balanced", "performance"] {
            let status = ProfileStatus::Available(
                parse_profile_info("low-power quiet balanced performance", profile)
                    .expect("profile is included in choices"),
            );
            let icon = profile_icon_svg(&status).expect("profile has an SVG");

            assert!(icon.starts_with(b"<svg"));
            icons.push(icon);
        }

        for index in 0..icons.len() {
            for other_index in index + 1..icons.len() {
                assert_ne!(icons[index], icons[other_index]);
            }
        }
    }

    #[test]
    fn charge_limit_tile_shows_current_percentage_without_battery_name() {
        assert_eq!(
            charge_limit_tile_label(90, Language::PortugueseBrazil),
            "Limite de carga · 90%"
        );
        assert_eq!(
            charge_limit_tile_label(100, Language::English),
            "Charge limit · 100%"
        );
    }

    #[test]
    fn localizes_diagnostic_labels_and_errors() {
        assert_eq!(
            diagnostic_section_title(Language::English, "Recursos do firmware"),
            "Firmware features"
        );
        assert_eq!(
            diagnostic_check_label(Language::English, "Limite de carga (BAT1)"),
            "Charge limit (BAT1)"
        );
        assert_eq!(
            localize_error(
                Language::English,
                "Falha ao consultar limite de carga: service unavailable"
            ),
            "Failed to read the charge limit: service unavailable"
        );
        assert_eq!(
            localize_error(
                Language::PortugueseBrazil,
                "Falha ao consultar limite de carga: service unavailable"
            ),
            "Falha ao consultar limite de carga: service unavailable"
        );
        assert_eq!(
            localize_error(
                Language::English,
                "O firmware não oferece a opção de carregamento USB."
            ),
            "The firmware does not provide the USB charging setting."
        );
        assert_eq!(
            localize_error(
                Language::English,
                "O firmware informou a opção da tampa como ligada, após solicitar desligada."
            ),
            "The firmware reported the lid setting as enabled, after requesting disabled."
        );
    }

    #[test]
    fn refresh_keeps_an_unapplied_battery_choice() {
        let previous = BatteryStatus::Available(vec![BatteryLimit {
            name: "BAT1".to_owned(),
            percent: 100,
            selected_percent: 91,
            disabled: false,
            applying: false,
        }]);
        let updated = BatteryStatus::Available(vec![BatteryLimit {
            name: "BAT1".to_owned(),
            percent: 100,
            selected_percent: 95,
            disabled: true,
            applying: false,
        }]);

        let BatteryStatus::Available(limits) = preserve_battery_selection(&previous, updated)
        else {
            panic!("battery service should report its available battery");
        };
        assert_eq!(limits[0].selected_percent, 91);
        assert!(!limits[0].disabled);
    }

    #[test]
    fn disabled_limit_cannot_change_slider_selection() {
        let mut limit = BatteryLimit {
            name: "BAT1".to_owned(),
            percent: 100,
            selected_percent: 91,
            disabled: true,
            applying: false,
        };

        update_selected_percent(&mut limit, 95);

        assert_eq!(limit.selected_percent, 91);
    }

    #[test]
    fn keyboard_backlight_refresh_keeps_pending_selection_within_new_range() {
        let previous = KeyboardBacklightStatus::Available(
            parse_keyboard_backlight(1, 4).expect("valid keyboard backlight state"),
        );
        let mut previous = previous;
        if let KeyboardBacklightStatus::Available(backlight) = &mut previous {
            backlight.selected = 4;
        }

        let updated = KeyboardBacklightStatus::Available(
            parse_keyboard_backlight(2, 3).expect("valid refreshed keyboard backlight state"),
        );
        let KeyboardBacklightStatus::Available(backlight) =
            preserve_keyboard_backlight_selection(&previous, updated)
        else {
            panic!("keyboard backlight should remain available");
        };

        assert_eq!(backlight.current, 2);
        assert_eq!(backlight.selected, 3);
    }

    #[test]
    fn keyboard_backlight_slider_does_not_change_while_applying() {
        let mut backlight = KeyboardBacklight {
            current: 1,
            selected: 2,
            max: 3,
            applying: true,
        };

        update_selected_keyboard_brightness(&mut backlight, 3);

        assert_eq!(backlight.selected, 2);
    }
}
