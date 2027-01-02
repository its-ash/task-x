// cortex Chrome extension: the service worker.
//
// It connects to the cortex runtime through the native messaging host (`com.cortex.chrome`,
// registered by `cortex-runtime chrome-install`). The host forwards requests from every running
// runtime; this worker answers them: tab work itself, and page work as CDP commands it relays to
// a tab with chrome.debugger. The protocol is in docs/chrome-bridge.md.
//
// The agent may drive every tab by default ("Let cortex use every tab" in the side panel); with
// that off, only tabs it opened (they go in the "cortex · automated" tab group) and tabs the
// user shared. Pause stops every request until the user resumes.

import { CDP_METHODS as CDP_METHOD_LIST, checkPageUrl, describe, iconColor, isDrivable, isQuiet, parseTabId, pushLog, resolveTarget, withDefaults } from './lib.js';

const HOST = 'com.cortex.chrome';
/** Tabs the agent opens are grouped under this title, so automated tabs are easy to tell apart. */
const GROUP_TITLE = 'cortex · automated';
const DEBUGGER_VERSION = '1.3';
const CDP_METHODS = new Set(CDP_METHOD_LIST);
const RECONNECT_ALARM = 'cortex-reconnect';
const VERSION = chrome.runtime.getManifest().version;

let port = null;
/** Connection state the side panel shows. */
const status = { connected: false, error: '', host: null, since: 0 };
/** Tabs the debugger is attached to. */
const attached = new Set();
/** In-memory copy of the session state; saved to storage.session on change. */
let state = { agentTabs: [], lastTab: null, groups: {}, paused: false, log: [] };
let settings = withDefaults();
const ready = load();

async function load() {
  const s = await chrome.storage.session.get('state');
  if (s.state) state = { ...state, ...s.state };
  const l = await chrome.storage.local.get('settings');
  settings = withDefaults(l.settings);
}

function save() {
  chrome.storage.session.set({ state }).catch(() => {});
  broadcast();
}

/** Pushes the current state to open side panels. */
function broadcast() {
  chrome.runtime.sendMessage({ type: 'state', state: view() }).catch(() => {});
  chrome.action.setBadgeText({ text: state.paused ? '❚❚' : status.connected ? '' : '!' }).catch(() => {});
  chrome.action.setBadgeBackgroundColor({ color: state.paused ? '#b45309' : '#b91c1c' }).catch(() => {});
  drawIcon(iconColor({ connected: status.connected, paused: state.paused }));
}

let drawnColor = null;

const MARK_PATHS = [
  'M3.92 4.31C3.28 4.95 3.28 6 3.92 6.64L17.36 20.08C18 20.72 19.05 20.72 19.69 20.08L20.08 19.69C20.72 19.05 20.72 18 20.08 17.36L6.64 3.92C6 3.28 4.95 3.28 4.31 3.92Z',
  'M13.72 7.57C13.5 7.78 13.5 8.13 13.72 8.34L15.66 10.28C15.87 10.5 16.22 10.5 16.43 10.28L20.08 6.64C20.72 6 20.72 4.95 20.08 4.31L19.69 3.92C19.05 3.28 18 3.28 17.36 3.92Z',
  'M3.92 17.36C3.28 18 3.28 19.05 3.92 19.69L4.31 20.08C4.95 20.72 6 20.72 6.64 20.08L10.28 16.43C10.5 16.22 10.5 15.87 10.28 15.66L8.34 13.72C8.13 13.5 7.78 13.5 7.57 13.72Z',
];

/**
 * Draws the toolbar icon in `color`: the rounded square with the cortex mark from icons/icon.svg.
 * Green while connected and active, grey otherwise. Without OffscreenCanvas the static icon stays.
 */
function drawIcon(color) {
  if (color === drawnColor) return;
  try {
    const paths = MARK_PATHS.map((d) => new Path2D(d));
    const imageData = {};
    for (const size of [16, 32]) {
      const c = new OffscreenCanvas(size, size);
      const g = c.getContext('2d');
      const s = size / 128;
      g.scale(s, s);
      g.fillStyle = color;
      g.beginPath();
      g.roundRect(4, 4, 120, 120, 28);
      g.fill();
      g.translate(18.4, 18.4);
      g.scale(3.8, 3.8);
      g.fillStyle = '#ffffff';
      for (const p of paths) g.fill(p);
      imageData[size] = g.getImageData(0, 0, size, size);
    }
    chrome.action.setIcon({ imageData }).then(() => (drawnColor = color), () => {});
  } catch {
    // No OffscreenCanvas (or no roundRect): the manifest's icon stays.
  }
}

function view() {
  return {
    status: { ...status },
    paused: state.paused,
    allTabs: settings.allTabs,
    agentTabs: state.agentTabs,
    lastTab: state.lastTab,
    attached: [...attached],
    log: state.log.slice(-100),
    version: VERSION,
    extensionId: chrome.runtime.id,
  };
}

function log(method, detail, ok, error) {
  pushLog(state.log, { t: Date.now(), method, detail, ok, error: error || '', quiet: ok && isQuiet(method) });
}

// ---- Connection to the runtime -------------------------------------------------------------

function connect() {
  if (port) return;
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    status.error = String(e.message || e);
    port = null;
    broadcast();
    return;
  }
  status.error = '';
  port.onMessage.addListener(onHostMessage);
  port.onDisconnect.addListener(() => {
    status.error = chrome.runtime.lastError?.message || 'the cortex host closed';
    status.connected = false;
    status.host = null;
    port = null;
    broadcast();
  });
}

function send(msg) {
  try {
    port?.postMessage(msg);
  } catch {
    // The port closed while a request ran; the runtime sees the hub close.
  }
}

async function onHostMessage(msg) {
  await ready;
  if (msg.event === 'host.ready') {
    status.connected = true;
    status.host = msg.params || null;
    status.since = Date.now();
    broadcast();
    return;
  }
  if (msg.id === undefined || msg.id === null) return;
  const { method, detail } = describe(msg.method, msg.params || {});
  try {
    if (state.paused && msg.method !== 'ping') throw new Error('the user paused cortex in Chrome; ask them to resume it from the cortex side panel');
    const handler = HANDLERS[msg.method];
    if (!handler) throw new Error(`unknown method ${msg.method}`);
    const result = await handler(msg.params || {});
    send({ id: msg.id, result });
    log(method, detail, true);
  } catch (e) {
    const message = String(e?.message || e);
    send({ id: msg.id, error: { message } });
    log(method, detail, false, message);
  }
  save();
}

// ---- Tabs the agent may use ----------------------------------------------------------------

function allowed(tabId) {
  return settings.allTabs || state.agentTabs.includes(tabId);
}

function tabInfo(t) {
  return { id: String(t.id), url: t.url || t.pendingUrl || '', title: t.title || '', active: !!t.active, windowId: t.windowId, agent: allowed(t.id) };
}

function share(tabId) {
  if (!state.agentTabs.includes(tabId)) state.agentTabs.push(tabId);
}

async function unshare(tabId) {
  state.agentTabs = state.agentTabs.filter((t) => t !== tabId);
  if (state.lastTab === tabId) state.lastTab = null;
  await detach(tabId);
}

/** Puts a tab in the window's cortex group, making the group when the window has none. */
async function group(tab) {
  try {
    const known = state.groups[tab.windowId];
    let groupId = null;
    if (known !== undefined) {
      try {
        await chrome.tabGroups.get(known);
        groupId = known;
      } catch {
        groupId = null;
      }
    }
    groupId = await chrome.tabs.group(groupId === null ? { tabIds: [tab.id], createProperties: { windowId: tab.windowId } } : { tabIds: [tab.id], groupId });
    state.groups[tab.windowId] = groupId;
    await chrome.tabGroups.update(groupId, { title: GROUP_TITLE, color: 'purple' });
  } catch {
    // Grouping is a convenience: a popup window cannot hold groups.
  }
}

/** Waits until the tab finishes loading, or the time runs out. */
function waitLoaded(tabId, timeoutMs) {
  return new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      chrome.tabs.onUpdated.removeListener(listener);
      clearTimeout(timer);
      resolve();
    };
    const listener = (id, change) => {
      if (id === tabId && change.status === 'complete') finish();
    };
    const timer = setTimeout(finish, Math.max(500, Math.min(timeoutMs || 5000, 30000)));
    chrome.tabs.onUpdated.addListener(listener);
    chrome.tabs.get(tabId).then((t) => t.status === 'complete' && finish(), finish);
  });
}

async function attach(tabId) {
  if (attached.has(tabId)) return;
  const tab = await chrome.tabs.get(tabId);
  if (!isDrivable(tab.url || tab.pendingUrl)) {
    throw new Error(`Chrome does not let extensions drive ${tab.url}; open an http(s) page instead`);
  }
  try {
    await chrome.debugger.attach({ tabId }, DEBUGGER_VERSION);
  } catch (e) {
    // Attached already, by this worker before it restarted.
    if (!/already attached/i.test(String(e.message))) throw e;
  }
  attached.add(tabId);
}

async function detach(tabId) {
  if (!attached.delete(tabId)) return;
  await chrome.debugger.detach({ tabId }).catch(() => {});
}

async function activeTabId() {
  const [t] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  return t?.id ?? null;
}

/** The tab a request names, or the default one; checked against what the agent may use. */
async function target(raw) {
  const requested = parseTabId(raw);
  const known = new Set((await chrome.tabs.query({})).map((t) => t.id));
  return resolveTarget({
    requested,
    lastTab: state.lastTab,
    activeTab: await activeTabId(),
    exists: (id) => known.has(id),
    allowed,
  });
}

// ---- Requests from the runtime --------------------------------------------------------------

const HANDLERS = {
  async ping() {
    const sharedIds = new Set(state.agentTabs);
    const sharedTabs = sharedIds.size
      ? (await chrome.tabs.query({}))
          .filter((t) => sharedIds.has(t.id))
          .map((t) => ({ id: String(t.id), title: t.title || '', url: t.url || '' }))
      : [];
    return { version: VERSION, paused: state.paused, sharedTabs };
  },

  async 'tabs.list'() {
    const all = await chrome.tabs.query({});
    const tabs = all.filter((t) => allowed(t.id)).map(tabInfo);
    return {
      tabs,
      count: tabs.length,
      hidden: all.length - tabs.length,
      note: settings.allTabs ? '' : 'Only tabs cortex opened or the user shared are listed; open a page with the open action.',
    };
  },

  async 'tabs.open'({ url, timeoutMs }) {
    const href = checkPageUrl(url);
    const tab = await chrome.tabs.create({ url: href, active: true });
    share(tab.id);
    state.lastTab = tab.id;
    await group(tab);
    await waitLoaded(tab.id, timeoutMs);
    return tabInfo(await chrome.tabs.get(tab.id));
  },

  async 'tabs.close'({ tabId }) {
    const id = await target(tabId);
    await detach(id);
    await chrome.tabs.remove(id);
    state.agentTabs = state.agentTabs.filter((t) => t !== id);
    if (state.lastTab === id) state.lastTab = null;
    return { closed: String(id) };
  },

  async attach({ tabId }) {
    const id = await target(tabId);
    await attach(id);
    state.lastTab = id;
    const t = await chrome.tabs.get(id);
    return { tabId: String(id), url: t.url || '', title: t.title || '' };
  },

  async cdp({ tabId, method, params }) {
    if (typeof method !== 'string' || !method) throw new Error('cdp needs a method');
    if (!CDP_METHODS.has(method)) throw new Error(`cdp method ${method} is not allowed`);
    const id = await target(tabId);
    await attach(id);
    try {
      return (await chrome.debugger.sendCommand({ tabId: id }, method, params || {})) ?? {};
    } catch (e) {
      throw new Error(`${method}: ${e.message || e}`);
    }
  },
};

// ---- Chrome events -----------------------------------------------------------------------------

chrome.debugger.onDetach.addListener(({ tabId }, reason) => {
  if (tabId === undefined || !attached.delete(tabId)) return;
  // The user pressed Cancel on Chrome's "is debugging this browser" bar: stop using the tab.
  if (reason === 'canceled_by_user') {
    state.agentTabs = state.agentTabs.filter((t) => t !== tabId);
    log('detach', `tab ${tabId}: cancelled by the user`, true);
  }
  save();
});

chrome.tabs.onRemoved.addListener((tabId) => {
  attached.delete(tabId);
  if (!state.agentTabs.includes(tabId) && state.lastTab !== tabId) return;
  state.agentTabs = state.agentTabs.filter((t) => t !== tabId);
  if (state.lastTab === tabId) state.lastTab = null;
  save();
});

chrome.tabs.onActivated.addListener(broadcast);

async function toggleShare(tabId) {
  await ready;
  if (tabId === null || tabId === undefined) return;
  if (state.agentTabs.includes(tabId)) await unshare(tabId);
  else share(tabId);
  save();
}

async function setPaused(paused) {
  await ready;
  state.paused = paused;
  if (paused) for (const t of [...attached]) await detach(t);
  log(paused ? 'pause' : 'resume', '', true);
  save();
}

chrome.commands.onCommand.addListener(async (command) => {
  if (command === 'share-tab') await toggleShare(await activeTabId());
  if (command === 'pause') await setPaused(!state.paused);
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === 'cortex-share' && tab?.id !== undefined) await toggleShare(tab.id);
});

chrome.runtime.onMessage.addListener((msg, _sender, reply) => {
  (async () => {
    await ready;
    switch (msg?.type) {
      case 'get':
        break;
      case 'reconnect':
        port?.disconnect();
        port = null;
        status.connected = false;
        connect();
        break;
      case 'share':
        await toggleShare(msg.tabId ?? (await activeTabId()));
        break;
      case 'pause':
        await setPaused(!!msg.paused);
        break;
      case 'allTabs':
        settings.allTabs = !!msg.value;
        await chrome.storage.local.set({ settings });
        log('setting', `every tab: ${settings.allTabs ? 'on' : 'off'}`, true);
        save();
        break;
      case 'clearLog':
        state.log = [];
        save();
        break;
      default:
        return reply({ error: 'unknown message' });
    }
    reply({ state: view() });
  })();
  return true;
});

chrome.alarms.onAlarm.addListener((a) => {
  if (a.name === RECONNECT_ALARM && !port) connect();
});

function setup() {
  chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true }).catch(() => {});
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({ id: 'cortex-share', title: 'Share this tab with cortex (or stop)', contexts: ['page', 'action'] });
  });
  chrome.alarms.create(RECONNECT_ALARM, { periodInMinutes: 1 });
}

chrome.runtime.onInstalled.addListener(setup);
chrome.runtime.onStartup.addListener(setup);

// An open native port keeps this worker alive; connect whenever it starts.
ready.then(() => {
  connect();
  broadcast();
});
