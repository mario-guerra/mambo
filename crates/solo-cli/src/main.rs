//! Command-line entry point for the SOLO Factory.

fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn main() {
    println!("solo {}", version());
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn smoke_check_passes() {
        assert_eq!(version(), "0.1.0");
    }
}
