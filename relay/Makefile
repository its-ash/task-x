.PHONY: run start test

run:
	npm run dev

start:
	npm run build
	pm2 startOrReload ecosystem.config.cjs --env production && pm2 save

test:
	npm test
