//! A program that the tests run as if it were a heavy command.

use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{self, Command};
use std::thread;
use std::time::Duration;

#[expect(clippy::zombie_processes, reason = "`leave` leaves one on purpose")]
fn main() {
    // The tests also copy this program to `node.exe`. The first word is then a script.
    let arguments: Vec<String> = env::args()
        .skip(1)
        .skip_while(|argument| argument.contains(".js"))
        .collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["exit", code] => process::exit(code.parse::<u32>().expect("a number").cast_signed()),
        // Print the input, then fail.
        ["cat"] => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text).expect("text");
            print!("{text}");
            process::exit(7);
        }
        ["print", ref words @ ..] => println!("{words:?}"),
        ["append", path, text] => {
            let mut file = fs::OpenOptions::new().append(true).create(true).open(path);
            file.as_mut()
                .expect("a file")
                .write_all(text.as_bytes())
                .expect("written");
        }
        // Say that the program has started, then use memory for a minute.
        ["wait", path, megabytes] => {
            let memory = vec![1_u8; megabytes.parse::<usize>().expect("a number") << 20];
            fs::write(path, process::id().to_string()).expect("written");
            thread::sleep(Duration::from_secs(60));
            drop(memory);
        }
        // Say that the program has started, then end well after any input.
        ["ask", path] => {
            fs::write(path, process::id().to_string()).expect("written");
            let _ = io::stdin().read(&mut [0]);
        }
        // Run `wait` in another process, and wait for it.
        ["nest", path, megabytes] => {
            let mut child = start_waiter(path, megabytes);
            child.wait().expect("ended");
        }
        // Leave `wait` running behind.
        ["leave", path] => {
            start_waiter(path, "0");
            while !Path::new(path).exists() {
                thread::sleep(Duration::from_millis(5));
            }
        }
        _ => panic!("unknown arguments: {arguments:?}"),
    }
}

fn start_waiter(path: &str, megabytes: &str) -> process::Child {
    Command::new(env::current_exe().expect("a path"))
        .args(["wait", path, megabytes])
        .spawn()
        .expect("started")
}
