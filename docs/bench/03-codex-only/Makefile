LLM_URL ?= http://127.0.0.1:9694/v1/chat/completions
LLM_MODEL ?= router/text

.PHONY: run start deploy
run:
	npm run dev

start:
	npm run build
	pm2 startOrReload ecosystem.config.cjs --env production && pm2 save

deploy:
	npm run build
	git checkout main
	git add -A
	@MSG=$$(git diff --cached | python3 -c 'import json,sys,urllib.request; diff=sys.stdin.read()[:12000]; req=urllib.request.Request("$(LLM_URL)", data=json.dumps({"model":"$(LLM_MODEL)","messages":[{"role":"system","content":"Generate one concise conventional commit message for the git diff. Output ONLY the commit message, no quotes, no markdown, no explanation."},{"role":"user","content":diff}],"temperature":0.2}).encode(), headers={"Content-Type":"application/json"}); print(json.loads(urllib.request.urlopen(req, timeout=5).read())["choices"][0]["message"]["content"].strip())' 2>/dev/null || true); \
	git commit -m "$${MSG:-chore: update}"
	git push origin main
