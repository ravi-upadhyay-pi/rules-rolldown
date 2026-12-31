//! Prints its argument in capitals.

use std::env;

fn main() {
    println!("{}", env::args().nth(1).unwrap_or_default().to_uppercase());
}
