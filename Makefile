.PHONY: lint
lint:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings

.PHONY: test
test:
	cargo test

.PHONY: build
build:
	docker build -t nsbox .

.PHONY: test-sandbox
test-sandbox:
	NSBOX_URL=http://localhost:8060 cargo test --test eval -- --ignored
