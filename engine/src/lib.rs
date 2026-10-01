//! agrotwin engine. Empty skeleton (plan step B2); semantics land here from phase 1.

/// Version of the engine crate, as reported to every binding.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_semver_like() {
        assert_eq!(version().split('.').count(), 3);
    }
}
