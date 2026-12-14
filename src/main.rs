// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::process::ExitCode;

use clap::{FromArgMatches, Parser};
use ocx_console::progress::ProgressManager;
use ocx_console::{ColorMode, DataInterface, Printer, ProgressMode, clap_styles};

use ocx_mirror::error::tls_exit_code;
use ocx_mirror::{Command, root_command};

mod tracing_init;

use tracing_init::{LogLevel, LogSettings};

#[derive(Parser)]
#[command(name = "ocx-mirror", about = "Mirror upstream binary releases into OCI registries")]
struct Cli {
    #[command(subcommand)]
    command: Command,

    /// The log level to use
    #[arg(short, long, value_enum, global = true)]
    log_level: Option<LogLevel>,

    // ocx's root output group (`ocx_console::Format`): `--format plain|json`
    // and its `--json` shorthand, before the subcommand, as in ocx.
    #[command(flatten)]
    format: ocx_console::Format,

    // Parsed early in main() via ColorMode::from_args(); this field exists
    // so clap recognizes --color and shows it in --help.
    /// When to use ANSI colors in output.
    #[arg(long, value_enum, value_name = "WHEN", default_value_t = Default::default(), global = true)]
    color: ColorMode,
}

#[tokio::main]
async fn main() -> ExitCode {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("Failed to install default crypto provider");

    let color_mode = ColorMode::from_args();
    let color_config = color_mode.config();
    color_config.apply();

    let styles = clap_styles(color_config.stdout);
    let matches = root_command::<Cli>()
        .color(color_mode.into())
        .styles(styles)
        .get_matches();
    let mut cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };

    // `None`, not `Some(Info)`: `LogSettings::build_env_filter` consults the
    // `OCX_LOG_CONSOLE` → `OCX_LOG_LEVEL` → `RUST_LOG` cascade only when no console
    // level was set, and falls back to INFO on its own when none is exported.
    // Defaulting here instead pinned the filter to INFO and made every one of
    // those variables a no-op — the state an operator hits the moment a fetch
    // fails and they reach for `RUST_LOG=debug`. `--log-level` still wins,
    // which is the precedence an explicit flag should have.
    let level = cli.log_level;
    // Span-free progress manager (ADR adr_progress_architecture), created
    // before the subscriber so its MultiProgress backs the fmt log writer.
    let progress = if ProgressMode::detect().stderr {
        ProgressManager::stderr()
    } else {
        ProgressManager::disabled()
    };
    if let Err(e) = LogSettings::default()
        .with_console_level(level)
        .with_stderr_color(color_config.stderr)
        .init_with_progress(&progress)
    {
        eprintln!("Failed to initialize logging: {e}");
        return ExitCode::FAILURE;
    }

    // Before any leg builds a client: a corporate CA bundle the operator
    // named that cannot be used fails here, under `ocx`'s own exit code for
    // it, never as a handshake error mid-run. `{:#}` renders the source
    // chain — `cannot read OCX_EXTRA_CA_CERTS=<path>` alone says nothing
    // about why, the OS reason is one level down.
    if let Err(error) = ocx_mirror::install_extra_roots() {
        let code = tls_exit_code(&error);
        log::error!("{:#}", anyhow::Error::from(error));
        return code.into();
    }

    let printer = DataInterface::new(Printer::new(color_config.stdout, color_config.stderr));
    cli.command.apply_format(cli.format.requested());
    match cli.command.execute(&printer, &progress).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            log::error!("{err:#}");
            err.kind_exit_code().into()
        }
    }
}
