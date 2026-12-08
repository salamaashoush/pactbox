//! `pactbox-chainweb-miner`: mines for a Chainweb node through its mining API.

use std::process::ExitCode;

use clap::Parser;
use pactbox_chainweb_miner::config::{Cli, Config};
use pactbox_chainweb_miner::log::Logger;
use pactbox_crypto::{encode_base16, generate_ed25519_keypair};

fn main() -> ExitCode {
  let cli = Cli::parse();
  let config = match Config::load(&cli) {
    Ok(c) => c,
    Err(e) => {
      eprintln!("error: {e}");
      return ExitCode::FAILURE;
    },
  };
  if cli.print_config {
    print!("{}", config.to_yaml());
    return ExitCode::SUCCESS;
  }
  if config.generate_key {
    return match generate_ed25519_keypair() {
      Ok(k) => {
        println!("public:  {}", encode_base16(&k.public));
        println!("private: {}", encode_base16(&k.secret));
        ExitCode::SUCCESS
      },
      Err(e) => {
        eprintln!("error: {e}");
        ExitCode::FAILURE
      },
    };
  }
  let log = Logger::new(config.log_level);
  match pactbox_chainweb_miner::run(&config, &log) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      log.error(&e);
      ExitCode::FAILURE
    },
  }
}
