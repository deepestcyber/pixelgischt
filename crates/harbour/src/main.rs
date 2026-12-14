use std::net::TcpListener;

use anyhow::{Context, anyhow};
use clap::Parser;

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
    if installations::list(&db)?.is_empty() {
        println!(
            "harbour: no installation yet; make one with `harbour --config FILE installation \
             add NAME`"
        );
    }
    if admins::list(&db)?.is_empty() {
        println!(
            "harbour: no admin yet; make one with `harbour --config FILE admin add NAME`, the \
             password on standard input"
        );
    }
    let listener = TcpListener::bind(&config.listen)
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
            github: harbour::GITHUB.into(),
        },
        db,
    )?;
    harbour::serve(listener, &harbour).context("serving")?;
    Ok(())
}

fn installation(db: &Database, command: InstallationCommand) -> anyhow::Result<()> {
    match command {
        InstallationCommand::Add { name } => {
            installations::add(db, &name)?;
            println!(
                "installation {name:?} made; register its captain's key with `installation key \
                 {name} KEY`, KEY as `captain key` prints it"
            );
        }
        InstallationCommand::Key { name, key } => {
            let key = pixelgischt::login::read_key(&key).map_err(|e| anyhow!("the key: {e}"))?;
            installations::register(db, &name, &key)?;
            println!("installation {name:?} knows its captain by this key now");
        }
        InstallationCommand::List => {
            let keys = installations::keys(db)?;
            for (id, name) in installations::list(db)? {
                match keys.get(&id) {
                    Some(key) => println!("{name} {}", pixelgischt::login::write_key(key)),
                    None => println!("{name}"),
                }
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
