<<<<<<< HEAD
fn main() {
    println!("Hello!");
=======
use std::env;
use std::fs;
use std::process;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
struct Task {
    name: String,
    done: bool,
>>>>>>> b300c36 (todolist)
}

fn load_tasks() -> Vec<Task> {
    match fs::read_to_string("todos.json") {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

fn save_tasks(tasks: &Vec<Task>) {
    let json = serde_json::to_string_pretty(tasks).unwrap();
    fs::write("todos.json", json).expect("Failed to save");
}

fn main() {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        print_help();
        return;
    }

    let command = &args[1];
    let mut tasks = load_tasks();

    match command.as_str() {
        "add" | "a" => {
            if args.len() < 3 {
                println!("Usage: chartodo add [task]");
                return;
            }
            let name = args[2].replace("-", " ");
            tasks.push(Task { name, done: false });
            save_tasks(&tasks);
            println!("Task added!");
        }
        "list" | "l" => {
            if tasks.is_empty() {
                println!("No tasks yet.");
            } else {
                for (i, t) in tasks.iter().enumerate() {
                    let status = if t.done { "[x]" } else { "[ ]" };
                    println!("{}. {} {}", i + 1, status, t.name);
                }
            }
        }
        "done" | "d" => {
            if args.len() < 3 {
                println!("Usage: chartodo done [position]");
                return;
            }
            let pos: usize = args[2].parse().unwrap_or(0);
            if pos >= 1 && pos <= tasks.len() {
                tasks[pos - 1].done = true;
                save_tasks(&tasks);
                println!("Marked done!");
            } else {
                println!("Invalid position");
            }
        }
        "remove" | "rm" => {
            if args.len() < 3 {
                println!("Usage: chartodo remove [position]");
                return;
            }
            let pos: usize = args[2].parse().unwrap_or(0);
            if pos >= 1 && pos <= tasks.len() {
                tasks.remove(pos - 1);
                save_tasks(&tasks);
                println!("Removed!");
            } else {
                println!("Invalid position");
            }
        }
        "help" | "h" => print_help(),
        "clearall" | "ca" => {
            tasks.clear();
            save_tasks(&tasks);
            println!("Cleared everything!");
        }
        _ => {
            println!("Unknown command: {}", command);
            print_help();
            process::exit(1);
        }
    }
}

fn print_help() {
    println!("Chartodo (simple version)");
    println!("Commands:");
    println!("  add [task]      add a task (use - for spaces)");
    println!("  list            show all tasks");
    println!("  done [pos]      mark task at position as done");
    println!("  remove [pos]    remove task at position");
    println!("  clearall        delete everything");
    println!("  help            show this help");
}