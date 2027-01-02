# Nova Studio Website

Static five-page agency site (`index.html`, `about.html`, `services.html`, `portfolio.html`, `contact.html`) built with semantic HTML5, layered OKLCH CSS (`css/tokens.css`, `css/base.css`, `css/components.css`, `css/pages.css`), and vanilla JS components (`js/data.js`, `js/components.js`, `js/app.js`).

## Conventions
- Keep all color and spacing values tokenized in `css/tokens.css`.
- Do not use `em` units for `font-size`, raw hex outside `tokens.css`, or `transition: all`.
- Use native `<dialog>` and `<details name>` for disclosures and modals.
- Run locally via `make run` (`node scripts/serve.mjs`).
