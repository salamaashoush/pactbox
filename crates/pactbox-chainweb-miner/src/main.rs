//! `pactbox-chainweb-miner`: mines for a Chainweb node through its mining API.

use std::process::ExitCode;

use clap::Parser;
use pactbox_chainweb_miner::config::{Cli, Config};
use pactbox_chainweb_miner::log::{Level, Logger};
use pactbox_chainweb_miner::{out, outln, ui};
use pactbox_crypto::{encode_base16, generate_ed25519_keypair};

fn main() -> ExitCode {
  let cli = Cli::parse();
  ui::init(cli.output.color, cli.output.quiet);

  if cli.list_devices {
    pactbox_chainweb_miner::list_devices(cli.output.json);
    return ExitCode::SUCCESS;
  }
  if cli.benchmark {
    pactbox_chainweb_miner::run_benchmark(cli.output.json);
    return ExitCode::SUCCESS;
  }

  let config = match Config::load(&cli) {
    Ok(c) => c,
    Err(e) => {
      ui::print_error(&e);
      return ExitCode::FAILURE;
    },
  };
  if cli.print_config {
    if cli.output.json {
      outln!("{}", config.to_json());
    } else {
      out!("{}", config.to_yaml());
    }
    return ExitCode::SUCCESS;
  }
  if config.generate_key {
    return generate_key(cli.output.json);
  }

  let level = if cli.output.quiet {
    config.log_level.min(Level::Warn)
  } else {
    config.log_level
  };
  let log = Logger::new(level);
  match pactbox_chainweb_miner::run(&config, &log) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      ui::print_error(&e);
      ExitCode::FAILURE
    },
  }
}

fn generate_key(json: bool) -> ExitCode {
  match generate_ed25519_keypair() {
    Ok(k) => {
      let public = encode_base16(&k.public);
      let private = encode_base16(&k.secret);
      if json {
        outln!("{{\"public\":\"{public}\",\"private\":\"{private}\",\"account\":\"k:{public}\"}}");
      } else if ui::is_rich_tty() && !ui::is_quiet() {
        ui::print_header("Generated Ed25519 Keypair");
        ui::print_kv("Public", &ui::cyan(&public), 9);
        ui::print_kv("Private", &ui::yellow(&private), 9);
        ui::print_kv("Account", &ui::code(&format!("k:{public}")), 9);
      } else {
        outln!("public:  {public}");
        outln!("private: {private}");
      }
      ExitCode::SUCCESS
    },
    Err(e) => {
      ui::print_error(&e.to_string());
      ExitCode::FAILURE
    },
  }
}
