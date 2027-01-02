# cortex for Chrome

Lets the cortex agent drive your own Chrome (signed in, no debug port) through its `browser`
tool. Loaded unpacked; it is not on the Chrome Web Store.

1. From the repository root: `make chrome-install` (builds and installs the runtime, then
   registers it with every Chromium browser you have).
2. `chrome://extensions` → **Developer mode** → **Load unpacked** → this folder.
3. Click the cortex toolbar button; the side panel should say **Connected**.

The toolbar icon is **green** while cortex is connected and active, and **grey** when it is not
connected or is paused.

cortex may use **every tab** by default; turn off **Let cortex use every tab** in the side panel to
limit it to the tabs it opened and the ones you share (**Share this tab**, or ⌘⇧Y). Pages it opens
appear in a purple **cortex · automated** tab group, and Chrome shows its own "started debugging
this browser" bar while cortex drives a tab. **Pause** stops everything.

Design and protocol: [`docs/chrome-bridge.md`](../docs/chrome-bridge.md). Tests: `npm --prefix chrome test`.
