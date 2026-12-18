use rdp_quick_cli::{Command, default_state_dir, request};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let command = match arguments
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] | ["help"] | ["--help"] | ["-h"] => {
            println!("Usage: rdp-quick-cli <show|hide|toggle|status|list|connect [id]>");
            return;
        }
        ["show"] => Command::Show,
        ["hide"] => Command::Hide,
        ["toggle"] => Command::Toggle,
        ["status"] => Command::Status,
        ["list"] => Command::List,
        ["connect"] => Command::Connect { id: None },
        ["connect", id] => Command::Connect {
            id: Some((*id).to_owned()),
        },
        _ => {
            eprintln!("Invalid command. Run rdp-quick-cli --help.");
            std::process::exit(2);
        }
    };
    match default_state_dir().and_then(|path| request(&path, command)) {
        Ok(value) => println!("{value}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
