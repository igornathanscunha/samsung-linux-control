use samsung_linux_control::diagnostics::{CheckStatus, collect};

fn main() {
    println!("Diagnóstico Samsung Galaxy Book (somente leitura)");

    for section in collect().sections {
        println!("\n{}", section.title);
        for check in section.checks {
            let value = match check.status {
                CheckStatus::Available(value) => value,
                CheckStatus::Unavailable => "não disponível".to_owned(),
                CheckStatus::Error(error) => format!("erro: {error}"),
            };
            println!("{}: {value}", check.label);
        }
    }
}
