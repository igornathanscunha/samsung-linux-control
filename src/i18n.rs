use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Language {
    PortugueseBrazil,
    #[default]
    English,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LanguagePreference {
    #[default]
    System,
    PortugueseBrazil,
    English,
}

impl LanguagePreference {
    pub fn language(self) -> Language {
        match self {
            Self::System => system_language(),
            Self::PortugueseBrazil => Language::PortugueseBrazil,
            Self::English => Language::English,
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::PortugueseBrazil => "pt-BR",
            Self::English => "en",
        }
    }

    fn from_value(value: &str) -> io::Result<Self> {
        match value.trim() {
            "system" => Ok(Self::System),
            "pt-BR" => Ok(Self::PortugueseBrazil),
            "en" => Ok(Self::English),
            value => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Preferência de idioma inválida: {value}"),
            )),
        }
    }
}

pub fn text(language: Language, portuguese: &'static str, english: &'static str) -> &'static str {
    match language {
        Language::PortugueseBrazil => portuguese,
        Language::English => english,
    }
}

pub fn language_for_locale(locale: &str) -> Language {
    let locale = locale.split(['.', '@']).next().unwrap_or_default();
    let mut parts = locale.split(['-', '_']);
    let language = parts.next().unwrap_or_default();
    let region = parts.next().unwrap_or_default();

    if language.eq_ignore_ascii_case("pt") && region.eq_ignore_ascii_case("BR") {
        Language::PortugueseBrazil
    } else {
        Language::English
    }
}

pub fn system_language() -> Language {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"]
        .into_iter()
        .filter_map(|name| env::var(name).ok())
        .find(|value| !value.trim().is_empty())
        .unwrap_or_default();
    let locale = locale.split(':').next().unwrap_or_default();
    language_for_locale(locale)
}

fn preference_path() -> io::Result<PathBuf> {
    if let Some(config_home) =
        env::var_os("XDG_CONFIG_HOME").filter(|path| Path::new(path).is_absolute())
    {
        return Ok(PathBuf::from(config_home)
            .join("samsung-linux-control")
            .join("language"));
    }
    let home = env::var_os("HOME")
        .filter(|path| !path.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME não está definido"))?;
    Ok(PathBuf::from(home).join(".config/samsung-linux-control/language"))
}

pub fn load_preference() -> io::Result<LanguagePreference> {
    let path = preference_path()?;
    match fs::read_to_string(path) {
        Ok(value) => LanguagePreference::from_value(&value),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(LanguagePreference::System),
        Err(error) => Err(error),
    }
}

pub fn save_preference(preference: LanguagePreference) -> io::Result<()> {
    let path = preference_path()?;
    let directory = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(directory)?;
    let temporary_path = directory.join(format!(".language-{}.tmp", std::process::id()));
    fs::write(&temporary_path, format!("{}\n", preference.value()))?;
    fs::rename(temporary_path, path)
}

#[cfg(test)]
mod tests {
    use super::{Language, LanguagePreference, language_for_locale};

    #[test]
    fn recognizes_brazilian_portuguese_locale_variants() {
        for locale in ["pt_BR.UTF-8", "pt-BR", "PT_br@euro"] {
            assert_eq!(language_for_locale(locale), Language::PortugueseBrazil);
        }
    }

    #[test]
    fn falls_back_to_english_for_unsupported_locales() {
        for locale in ["en_US.UTF-8", "pt_PT.UTF-8", "fr_FR.UTF-8", "C", ""] {
            assert_eq!(language_for_locale(locale), Language::English);
        }
    }

    #[test]
    fn manual_language_preferences_resolve_independently_of_the_system_locale() {
        assert_eq!(
            LanguagePreference::PortugueseBrazil.language(),
            Language::PortugueseBrazil
        );
        assert_eq!(LanguagePreference::English.language(), Language::English);
    }

    #[test]
    fn parses_persisted_language_preferences_and_rejects_unknown_values() {
        assert_eq!(
            LanguagePreference::from_value("system\n").expect("valid system preference"),
            LanguagePreference::System
        );
        assert_eq!(
            LanguagePreference::from_value("pt-BR").expect("valid Portuguese preference"),
            LanguagePreference::PortugueseBrazil
        );
        assert_eq!(
            LanguagePreference::from_value("en").expect("valid English preference"),
            LanguagePreference::English
        );
        assert!(LanguagePreference::from_value("fr").is_err());
    }
}
