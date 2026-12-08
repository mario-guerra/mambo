.PHONY: fmt clippy test tla

fmt:
	cargo fmt --check

clippy:
	cargo clippy --workspace --all-targets -- -D warnings

test:
	cargo test --workspace

# MAMBO-3-54: headless TLC model check of the Gate-D machine spec
# (specs/tla/GateD.tla). Host/CI tool only (Java + pinned tla2tools.jar);
# never a crate dependency, never run by cargo test.
tla:
	../scripts/tla-check.sh
