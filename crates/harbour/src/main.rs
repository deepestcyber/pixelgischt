use anyhow::{Context, anyhow};
use clap::Parser;
use tiny_http::Server;

use harbour::admins;
use harbour::config::{self, AdminCommand, Command, Config, InstallationCommand};
use harbour::db::Database;
use harbour::installations;
use harbour::{Harbour, Limits, Settings, Timing};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let file = config::load(&config.config)?;
    let db = Database::open(&file.database)
        .with_context(|| format!("opening the database {}", file.database.display()))?;
    match config.command {
        Some(Command::Installation { command }) => return installation(&db, command),
        Some(Command::Admin { command }) => return admin(&db, command),
        None => {}
    }
    match &file.token {
        Some(token) => {
            if installations::adopt(&db, &token.read()?)? {
                println!(
                    "harbour: the configuration's token is now the token of installation {:?}",
                    installations::FIRST
                );
            } else {
                println!(
                    "harbour: the configuration's token is ignored: the installations are in the \
                     database"
                );
            }
        }
        None if installations::list(&db)?.is_empty() => {
            println!(
                "harbour: no installation yet; make one with `harbour --config FILE installation \
                 add NAME`"
            );
        }
        None => {}
    }
    if admins::list(&db)?.is_empty() {
        println!(
            "harbour: no admin yet; make one with `harbour --config FILE admin add NAME`, the \
             password on standard input"
        );
    }
    let server = Server::http(&config.listen)
        .map_err(|e| anyhow!("{e}"))
        .with_context(|| format!("listening on {}", config.listen))?;
    println!(
        "harbour: listening on {}{}",
        config.listen,
        if file.forwarded {
            ", behind a proxy"
        } else {
            ""
        }
    );
    let harbour = Harbour::new(
        Settings {
            forwarded: file.forwarded,
            timing: Timing::default(),
            limits: Limits::default(),
        },
        db,
    )?;
    harbour::serve(server, &harbour);
    Ok(())
}

fn installation(db: &Database, command: InstallationCommand) -> anyhow::Result<()> {
    match command {
        InstallationCommand::Add { name } => {
            let (_, token) = installations::add(db, &name)?;
            println!("installation {name:?} made; its token, shown only now:\n{token}");
        }
        InstallationCommand::Token { name } => {
            let token = installations::renew(db, &name)?;
            println!("installation {name:?} has a new token, shown only now:\n{token}");
        }
        InstallationCommand::List => {
            for name in installations::list(db)?.values() {
                println!("{name}");
            }
        }
    }
    Ok(())
}

fn admin(db: &Database, command: AdminCommand) -> anyhow::Result<()> {
    match command {
        AdminCommand::Add { name } => {
            admins::add(db, &name, &password()?)?;
            println!("admin {name:?} made");
        }
        AdminCommand::Password { name } => {
            admins::set_password(db, &name, &password()?)?;
            println!("admin {name:?} has a new password; their sessions ended");
        }
        AdminCommand::List => {
            for name in admins::list(db)?.values() {
                println!("{name}");
            }
        }
    }
    Ok(())
}

/// The first line of standard input.
fn password() -> anyhow::Result<String> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .context("reading the password from standard input")?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}
