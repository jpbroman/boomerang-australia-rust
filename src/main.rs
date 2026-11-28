use std::{env, process};

use boomerang_australia::game::{number, trim};
use boomerang_australia::net;

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let legacy = arguments.iter().any(|argument| argument == "--legacy");
    let arguments: Vec<String> = arguments
        .into_iter()
        .filter(|argument| argument != "--legacy")
        .collect();
    let result = match arguments.as_slice() {
        [host] if !trim(host).is_empty() => net::run_client(&trim(host), !legacy),
        [humans, bots] => {
            let humans = number(humans);
            let bots = number(bots);
            if !(0..=4).contains(&humans)
                || !(0..=4).contains(&bots)
                || !(2..=4).contains(&(humans + bots))
            {
                Err("Use nonnegative counts totaling 2–4 players.".to_owned())
            } else {
                net::run_server(humans as usize, bots as usize)
            }
        }
        _ => {
            eprintln!("Usage: boomerang-australia <network players> <bots>");
            eprintln!("       boomerang-australia [--legacy] <server host>");
            process::exit(1);
        }
    };

    if let Err(error) = result {
        eprintln!("Boomerang Australia: {}", error);
        process::exit(1);
    }
}
