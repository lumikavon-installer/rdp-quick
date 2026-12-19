mod arguments;

use arguments::Arguments;
use clap::{CommandFactory, Parser, error::ErrorKind};
use rdp_quick_cli::{default_state_dir, request};

fn main() {
    let arguments = match Arguments::try_parse() {
        Ok(arguments) => arguments,
        Err(error) if error.kind() == ErrorKind::DisplayHelp => error.exit(),
        Err(_) => {
            // Parser errors can include raw arguments, including accidental credentials.
            eprintln!("Invalid command. Run rdp-quick-cli --help.");
            std::process::exit(2);
        }
    };
    let Some(command) = arguments.command else {
        let _ = Arguments::command().print_help();
        return;
    };
    let result = command
        .into_wire()
        .map_err(str::to_owned)
        .and_then(|command| request(&default_state_dir()?, command));
    match result {
        Ok(value) => println!("{value}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
