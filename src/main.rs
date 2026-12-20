fn main() {
    println!("{}", greeting());
}

fn greeting() -> String {
    format!("api-tester {}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greeting_includes_version() {
        assert!(greeting().ends_with(env!("CARGO_PKG_VERSION")));
    }
}
