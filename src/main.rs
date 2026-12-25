// SPDX-License-Identifier: GPL-3.0-or-later
use std::process::ExitCode;

use thunar_image_converter::cli::{self, Command, UsageError};
use thunar_image_converter::i18n::tr;
use thunar_image_converter::{uca, ui, APP_NAME, APP_VERSION};

fn run() -> i32 {
    match cli::parse(std::env::args_os().skip(1)) {
        Err(UsageError(message)) => {
            eprintln!("{message}");
            1
        }
        Ok(Command::Help) => {
            print!("{}", cli::help_text());
            0
        }
        Ok(Command::Version) => {
            println!("{APP_NAME} {APP_VERSION}");
            0
        }
        Ok(Command::Uca { action, file, binary }) => {
            let file = file.unwrap_or_else(uca::default_file);
            let binary = match binary {
                Some(binary) => binary.into_string().map_err(|_| ()),
                None => std::env::current_exe()
                    .and_then(std::fs::canonicalize)
                    .map_err(|_| ())
                    .and_then(|p| p.into_os_string().into_string().map_err(|_| ())),
            };
            match binary {
                Ok(binary) => uca::run(action, &file, &binary),
                Err(()) => {
                    eprintln!("The executable path must be valid UTF-8; pass it with --binary.");
                    1
                }
            }
        }
        Ok(Command::Gui { mode: None, .. }) => ui::run_error(
            tr("Invalid operation"),
            tr("Choose exactly one operation: --resize, --rotate-left, --rotate-right or --convert."),
        ),
        Ok(Command::Gui { mode: Some(mode), arguments }) => {
            let inputs = cli::local_inputs(&arguments);
            if inputs.is_empty() {
                ui::run_error(tr("No images selected"), tr("No valid local image files or folders were provided."))
            } else {
                ui::run_dialog(mode, inputs)
            }
        }
    }
}

fn main() -> ExitCode {
    ExitCode::from(u8::try_from(run()).unwrap_or(1))
}
