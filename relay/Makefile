.PHONY: run start test

run:
	cargo run

start:
	cargo build --release
	pm2 startOrReload ecosystem.config.cjs --env production && pm2 save

test:
	cargo test
