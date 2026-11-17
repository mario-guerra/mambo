//! Placeholder crate for the SOLO Factory model-gateway component.

/// Confirms the crate is linked into the workspace.
pub fn smoke_check() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::smoke_check;

    #[test]
    fn smoke_check_passes() {
        assert!(smoke_check());
    }
}
