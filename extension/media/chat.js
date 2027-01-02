// task-x chat webview. Text is always inserted with textContent; model output is never parsed as HTML.
(() => {
  const vscode = acquireVsCodeApi();
  const $ = (id) => document.getElementById(id);
  const log = $('log'), input = $('input'), send = $('send'), progress = $('progress');
  const composerWrap = $('composerWrap'), inputBackdrop = $('inputBackdrop'), codeBtn = $('codeBtn');
  const modelBtn = $('modelBtn'), agentBtn = $('agentBtn'), settingsBtn = $('settingsBtn'), effortBtn = $('effortBtn'), mcpBtn = $('mcpBtn'), chromeBtn = $('chromeBtn');
  const nightPlanBtn = $('nightPlanBtn'), nightLoopBtn = $('nightLoopBtn');
  const refineBtn = $('refineBtn');

  const RUN_MODES = {
    ask: ['Ask', 'question', 'Ask a question about your code'],
    plan: ['Plan', 'checklist', 'Describe the change to plan'],
    agent: ['Agent', 'sparkle', 'Describe a task or drop an image'],
    team: ['Team', 'organization', 'Describe work to split into parallel tasks'],
  };
  const ROLE_ICONS = { research: 'search', implementation: 'code', testing: 'beaker', review: 'eye', documentation: 'book' };
  const TOOL_LABELS = {
    read_file: 'Read', read_range: 'Read', read_multiple_files: 'Read files', read_symbol: 'Read symbol', get_file_outline: 'Outlined',
    list_files: 'Listed', find_files: 'Found files', get_file_tree: 'Listed tree', get_file_metadata: 'Inspected', detect_language: 'Inspected',
    get_project_structure: 'Inspected project', search_text: 'Searched', search_regex: 'Searched', find_all: 'Searched', find_symbol: 'Found symbol',
    search_context: 'Searched index', change_impact: 'Traced dependents', explore_code: 'Explored code', find_definition: 'Found definition', find_references: 'Found references', search_files_by_content: 'Searched', replace_text: 'Edited',
    replace_all: 'Edited', insert_at_line: 'Edited', delete_range: 'Edited', apply_patch: 'Patched', create_file: 'Created', rename_file: 'Renamed',
    delete_file: 'Deleted', git_status: 'Git status', git_diff: 'Git diff', git_log: 'Git log', git_show: 'Git show', get_changed_files: 'Changed files',
    get_file_history: 'File history', format_code: 'Formatted', run_linter: 'Linted', run_tests: 'Ran tests', check_build: 'Built',
    get_diagnostics: 'Checked problems', run_command: 'Ran', read_skill: 'Loaded skill', web_fetch: 'Fetched',
    multi_search: 'Searched', read_log: 'Read log', remember: 'Remembered', find_tool: 'Loaded tools', summarize_file: 'Summarized', render_svg: 'Rendered SVG', export_png: 'Exported PNG',
    Read: 'Read', Write: 'Wrote', Edit: 'Edited', MultiEdit: 'Edited', NotebookEdit: 'Edited notebook', Bash: 'Ran', BashOutput: 'Read output',
    KillShell: 'Stopped shell', Grep: 'Searched', Glob: 'Found files', LS: 'Listed', TodoWrite: 'Updated todos', WebFetch: 'Fetched',
    WebSearch: 'Searched web', browser: 'VS Code browser', Skill: 'Used skill', Task: 'Subagent', ExitPlanMode: 'Finished plan', run_subagent: 'Subagent', worktree_apply: 'Applied worktree', worktree_discard: 'Discarded worktree',
    // Your message to a running subtask, on its card and its board row.
    user_message: 'You:',
  };

  // A successful edit tool shows as its edit card, not as a row (a failed edit still shows as a row).
  const toolStateLabel = (tool, plain, st) => {
    if (EDIT_TOOLS.has(tool)) return { run: 'Editing', fail: 'Edit failed' }[st] || plain;
    if (tool === 'remember') return { run: 'Saving note', fail: 'Note failed' }[st] || plain;
    if (tool === 'todo_write' || tool === 'TodoWrite') return { run: 'Updating todos', fail: 'Todo update failed' }[st] || plain;
    return plain;
  };
  const EDIT_TOOLS = new Set(['replace_text', 'replace_all', 'insert_at_line', 'delete_range', 'apply_patch', 'create_file', 'rename_file', 'delete_file', 'Write', 'Edit', 'MultiEdit', 'NotebookEdit']);
  let replaying = false; // true while the saved history is drawn: no enter animations
  const enter = (e, cls = 'enter') => { if (!replaying) e.classList.add(cls); return e; };
  let state = { busy: false, autoCommit: false, modelGroups: [], active: null };
  let turn = null; // { el, response: Element|null, items: Item[] }
  let visibleTurns = []; // rendered turns in #log, earliest first
  let drawnTurns = null; // temp list while drawing an earlier page
  let current = null; // streaming assistant body
  // Where new turns go: the log, or a fragment while earlier turns of a long chat are drawn.
  let sink = log;
  let older = []; // rows of a long chat not drawn yet, earliest first (see drawOlder)
  let drawingOlder = false;
  // Above this many files, lists of changed files show only the count.
  const MAX_LISTED_FILES = 30;
  let renderQueued = false;

  // ---------- DOM helpers ----------
  const el = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  };
  const BRAND_PATHS = [
    'M3.92 4.31C3.28 4.95 3.28 6 3.92 6.64L17.36 20.08C18 20.72 19.05 20.72 19.69 20.08L20.08 19.69C20.72 19.05 20.72 18 20.08 17.36L6.64 3.92C6 3.28 4.95 3.28 4.31 3.92Z',
    'M13.72 7.57C13.5 7.78 13.5 8.13 13.72 8.34L15.66 10.28C15.87 10.5 16.22 10.5 16.43 10.28L20.08 6.64C20.72 6 20.72 4.95 20.08 4.31L19.69 3.92C19.05 3.28 18 3.28 17.36 3.92Z',
    'M3.92 17.36C3.28 18 3.28 19.05 3.92 19.69L4.31 20.08C4.95 20.72 6 20.72 6.64 20.08L10.28 16.43C10.5 16.22 10.5 15.87 10.28 15.66L8.34 13.72C8.13 13.5 7.78 13.5 7.57 13.72Z',
  ];
  const brandLogoSvg = (cls = '') => {
    const ns = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(ns, 'svg');
    if (cls) svg.setAttribute('class', cls);
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    BRAND_PATHS.forEach((d, i) => {
      const p = document.createElementNS(ns, 'path');
      p.setAttribute('d', d);
      if (i === 1) p.setAttribute('class', 'brand-accent');
      svg.append(p);
    });
    return svg;
  };
  const icon = (name, extra = '') => {
    const cls = name === 'task-x' ? `tx-mark${extra ? ' ' + extra : ''}` : `codicon codicon-${name}${extra ? ' ' + extra : ''}`;
    const i = el('span', cls);
    i.setAttribute('aria-hidden', 'true');
    return i;
  };
  const button = (cls, content, onClick, title) => {
    const b = el('button', cls);
    b.type = 'button';
    for (const c of [].concat(content)) b.append(typeof c === 'string' ? document.createTextNode(c) : c);
    if (title) { b.title = title; if (!b.textContent.trim()) b.setAttribute('aria-label', title); }
    b.addEventListener('click', onClick);
    return b;
  };
  const nearBottom = () => log.scrollHeight - log.scrollTop - log.clientHeight < 80;
  // Sticks to the bottom until the user scrolls up; rAF-coalesced so rapid DOM updates never thrash layout.
  let stick = true, scrollQueued = false;
  const scroll = (force) => {
    if (force) stick = true;
    if (!stick || scrollQueued) return;
    scrollQueued = true;
    requestAnimationFrame(() => {
      scrollQueued = false;
      if (stick) log.scrollTop = log.scrollHeight;
    });
  };
  log.addEventListener('scroll', () => { stick = nearBottom(); }, { passive: true });
  const pin = () => { if (!replaying && stick) scroll(); };
  new MutationObserver(pin).observe(log, { childList: true, subtree: true });
  new ResizeObserver(pin).observe(log);
  log.addEventListener('load', pin, true);
  log.addEventListener('toggle', pin, true);

  // ---------- Menus (popover="auto": light dismiss + Escape for free) ----------
  function openMenu(anchor, build) {
    document.querySelectorAll('.menu').forEach((m) => m.remove());
    const menu = el('div', 'menu');
    menu.popover = 'auto';
    menu.setAttribute('role', 'menu');
    build(menu);
    document.body.append(menu);
    menu.addEventListener('toggle', (e) => {
      if (e.newState === 'closed') { if (menu.contains(document.activeElement) || document.activeElement === document.body) anchor.focus(); menu.remove(); anchor.setAttribute('aria-expanded', 'false'); }
    });
    menu.showPopover();
    anchor.setAttribute('aria-expanded', 'true');
    menu.place = () => place(menu, anchor);
    menu.place();
    const visible = () => [...menu.querySelectorAll('.menu-item')].filter((i) => !i.hidden);
    // Looked up on each key: a menu that redraws itself replaces its search box.
    const searchBox = () => menu.querySelector('.menu-search input');
    if (searchBox()) searchBox().focus();
    else (visible().find((i) => i.getAttribute('aria-checked') === 'true') ?? visible()[0])?.focus();
    menu.addEventListener('keydown', (e) => {
      const search = searchBox();
      const items = visible();
      const i = items.indexOf(document.activeElement);
      const go = (n) => { e.preventDefault(); items[(n + items.length) % items.length]?.focus(); };
      // Home and End stay with a text field or a slider.
      const inSearch = e.target === search || e.target.type === 'range';
      if (e.key === 'ArrowDown') go(i + 1);
      else if (e.key === 'ArrowUp') i <= 0 && search ? (e.preventDefault(), search.focus()) : go(i - 1);
      else if (e.key === 'Home' && !inSearch) go(0);
      else if (e.key === 'End' && !inSearch) go(items.length - 1);
      // The model picker has more than one area (search, providers, models), so Tab moves between them.
      else if (e.key === 'Tab' && !menu.classList.contains('model-picker')) menu.hidePopover();
    });
    return menu;
  }
  // Opens on the side with more room; the height is capped to that room so the list scrolls inside.
  function place(menu, anchor) {
    const r = anchor.getBoundingClientRect();
    const roomAbove = r.top - 8, roomBelow = innerHeight - r.bottom - 8;
    const above = roomAbove >= roomBelow;
    menu.style.maxHeight = Math.max(120, above ? roomAbove : roomBelow) + 'px';
    const w = menu.offsetWidth, h = menu.offsetHeight;
    menu.style.left = Math.max(4, Math.min(r.left, innerWidth - w - 4)) + 'px';
    menu.style.top = Math.max(4, above ? r.top - h - 4 : Math.min(r.bottom + 4, innerHeight - h - 4)) + 'px';
  }
  function menuItem(menu, { icon: ic, title, desc, checked, onSelect }) {
    const b = el('button', 'menu-item');
    b.type = 'button';
    b.setAttribute('role', checked === undefined ? 'menuitem' : 'menuitemradio');
    if (checked !== undefined) b.setAttribute('aria-checked', String(!!checked));
    b.append(checked === undefined ? (ic ? icon(ic) : el('span')) : icon('check', 'check'));
    const t = el('span', 'title');
    if (ic && checked !== undefined) t.append(icon(ic));
    t.append(document.createTextNode(title));
    b.append(t);
    if (desc) b.append(el('span', 'desc', desc));
    b.addEventListener('click', () => { b.closest('.menu')?.hidePopover(); onSelect(); });
    menu.append(b);
  }
  const menuHeader = (menu, text) => menu.append(el('div', 'menu-header', text));

  // ---------- Model picker: providers on the left, their models on the right ----------
  // Models picked before, listed first on the "All models" page.
  const MAX_RECENT = 5;
  const CAPS = { tools: ['tools', 'Tools'], vision: ['eye', 'Vision'], thinking: ['lightbulb', 'Thinking'], embedding: ['symbol-array', 'Embedding'] };
  const recentModels = () => vscode.getState()?.recent ?? [];
  function rememberModel(kind, model) {
    const recent = [{ kind, model }, ...recentModels().filter((r) => r.kind !== kind || r.model !== model)].slice(0, MAX_RECENT);
    vscode.setState({ ...(vscode.getState() || {}), recent });
  }
  // Every word of the query must appear in the model id, its provider, its size, or its capabilities.
  const hits = (query, m, g) => {
    const hay = `${m.id} ${m.displayName || ''} ${g.label} ${m.details} ${m.caps.join(' ')}`.toLowerCase();
    return query.split(/\s+/).filter(Boolean).every((w) => hay.includes(w));
  };
  // The picker is refilled when the model lists, the query, or the provider page change.
  let modelMenu = null;
  // The model menu sets the chat model, a Loop Mode model ('planner' Think, 'worker' Loop), or a tool
  // model from the settings dialog ('refine', 'helper'). Loop, Refine, and Helper take provider models only.
  const menuTarget = () => modelMenu?.target ?? 'main';
  const TARGET_MODEL = { planner: 'nightPlanner', worker: 'nightWorker', refine: 'refineModel', helper: 'helperModel' };
  const targetModel = (t) => (TARGET_MODEL[t] ? state[TARGET_MODEL[t]] : state.active);
  const providerOnly = (t) => t === 'worker' || t === 'refine' || t === 'helper';
  // Claude Code and Antigravity can also plan for Loop Mode; worker, refine, and helper pick provider models.
  const groupAllowed = (t, kind) => !(providerOnly(t) && (kind === 'claudeCode' || kind === 'antigravity' || kind === 'codex' || kind === 'grok'));
  const menuGroups = () => state.modelGroups.filter((g) => groupAllowed(menuTarget(), g.kind));
  // The same model: an Ollama name without a tag means `:latest`.
  const sameModel = (a, b) => !!a && !!b && (a === b || a === `${b}:latest` || b === `${a}:latest`);
  const isCurrent = (current, g, m) => current?.kind === g.kind && sameModel(current?.model, m.id);
  const groupIcon = (g) => (g.kind === 'claudeCode' ? 'sparkle' : g.kind === 'antigravity' ? 'rocket' : g.kind === 'codex' ? 'terminal' : g.kind === 'grok' ? 'zap' : g.local ? 'vm' : 'cloud');
  // Brand colours: Claude's colour for Claude Code and Anthropic, the vendor's for OpenAI; a gateway
  // (OpenAI-compatible, Ollama) takes the colour of the model family it serves.
  const FAMILIES = [[/claude|opus|sonnet|haiku/i, 'claude'], [/gpt|^o\d|codex|openai/i, 'openai'], [/gemini|gemma/i, 'gemini'], [/llama/i, 'meta'], [/qwen|qwq/i, 'qwen'], [/mistral|mixtral|codestral|devstral|magistral/i, 'mistral'], [/deepseek/i, 'deepseek'], [/grok/i, 'grok'], [/kimi|moonshot/i, 'kimi'], [/glm|zhipu/i, 'glm']];
  const brandOf = (g, model) => {
    const b = g?.brand || g?.kind;
    if (b === 'claudeCode' || b === 'anthropic') return 'claude';
    if (b === 'openai' || b === 'codex') return 'openai';
    if (b === 'antigravity') return 'gemini';
    if (b === 'grok') return FAMILIES.find(([re]) => re.test(model || ''))?.[1] ?? 'grok';
    return FAMILIES.find(([re]) => re.test(model || ''))?.[1] ?? (b === 'ollama' ? 'ollama' : 'other');
  };
  const tintBrand = (node, g, model) => { node.dataset.brand = brandOf(g, model); return node; };
  // One row per model: id, context size, capability icons, and size or provider below.
  function modelRow(list, g, m, { showProvider, checked, onSelect }) {
    const b = el('button', 'menu-item model-item');
    b.type = 'button';
    b.setAttribute('role', 'menuitemradio');
    b.setAttribute('aria-checked', String(!!checked));
    const meta = el('span', 'model-meta');
    if (m.ctx) meta.append(el('span', 'model-ctx', m.ctx));
    for (const c of m.caps) {
      const [ic, label] = CAPS[c] ?? ['circle-small', c];
      const i = icon(ic, 'model-cap');
      i.title = label;
      meta.append(i);
    }
    // The name gets the whole first line; size, context, and capabilities go on the line below it.
    const sub = [showProvider ? g.label : '', m.details].filter(Boolean).join(' · ');
    if (sub) meta.append(el('span', 'model-sub', sub));
    b.append(icon('check', 'check'), el('span', 'title', m.displayName || m.id));
    if (meta.childNodes.length) b.append(meta);
    b.title = [m.id, m.ctx && `${m.ctx} context`, m.caps.map((c) => CAPS[c]?.[1] ?? c).join(', '), m.details].filter(Boolean).join(' · ');
    b.addEventListener('click', () => { b.closest('.menu')?.hidePopover(); onSelect(); });
    list.append(b);
  }
  // Left side: All models, then one page per provider with its model count and status.
  function renderModelSide() {
    const { side, menu } = modelMenu;
    const groups = menuGroups();
    if (modelMenu.tab !== 'all' && !groups.some((g) => g.kind === modelMenu.tab)) modelMenu.tab = 'all';
    const page = (kind, label, ic, count, status, g) => {
      const t = button('mp-prov', [icon(ic), el('span', 'mp-name', label)], () => { modelMenu.tab = kind; fillModels(); modelMenu.input.focus(); }, label);
      if (g) tintBrand(t, g, g.models[0]?.id);
      t.setAttribute('role', 'tab');
      t.setAttribute('aria-selected', String(kind === modelMenu.tab));
      t.append(status === 'loading' ? icon('loading', 'codicon-modifier-spin mp-status') : status === 'error' ? icon('warning', 'mp-status warn') : el('span', 'mp-count', count));
      return t;
    };
    const total = groups.reduce((n, g) => n + g.models.length, 0);
    const add = button('mp-prov mp-add', [icon('add'), el('span', 'mp-name', 'Add provider…')], () => { menu.hidePopover(); vscode.postMessage({ type: 'addProvider' }); }, 'Add a provider');
    side.replaceChildren(
      page('all', 'All models', 'list-flat', String(total)),
      ...groups.map((g) => page(g.kind, g.label, groupIcon(g), String(g.models.length), g.loading ? 'loading' : g.error ? 'error' : '', g)),
      add,
    );
  }
  function fillModels() {
    if (!modelMenu) return;
    const { list, input: q } = modelMenu;
    renderModelSide();
    const query = q.value.trim().toLowerCase();
    const focused = document.activeElement === q;
    list.replaceChildren();
    const target = menuTarget();
    const current = targetModel(target);
    const pick = (kind, model) => {
      rememberModel(kind, model);
      vscode.postMessage(target === 'main' ? { type: 'selectModel', kind, model, scope: modelMenu?.scope?.value ?? 'global' } : { type: 'selectNightModel', role: target, kind, model });
    };
    const all = modelMenu.tab === 'all';
    const groups = all ? menuGroups() : menuGroups().filter((g) => g.kind === modelMenu.tab);
    let shown = 0;
    // Refine and Helper can go back to their default.
    if ((target === 'refine' || target === 'helper') && all && !query) {
      menuItem(list, {
        icon: 'discard', title: target === 'refine' ? 'Routed or chat model (default)' : 'Chat model (default)',
        desc: target === 'refine' ? 'Refine with the task-x.routing model for the prompt, else the chat model.' : 'Summaries and research subagents use the chat model.',
        checked: !current, onSelect: () => vscode.postMessage({ type: 'selectNightModel', role: target, kind: '', model: '' }),
      });
    }
    if (all && !query) {
      const recent = recentModels()
        .map((r) => { const g = groups.find((x) => x.kind === r.kind); const m = g?.models.find((x) => x.id === r.model); return g && m ? { g, m } : null; })
        .filter(Boolean);
      if (recent.length) menuHeader(list, 'Recent');
      for (const { g, m } of recent) modelRow(list, g, m, { showProvider: true, checked: isCurrent(current, g, m), onSelect: () => pick(g.kind, m.id) });
    }
    for (const g of groups) {
      const models = g.models.filter((m) => !query || hits(query, m, g));
      if (query && !models.length) continue;
      const head = tintBrand(el('div', 'menu-header mp-head'), g, g.models[0]?.id);
      head.append(icon(groupIcon(g)), el('span', null, g.label));
      if (g.loading) head.append(icon('loading', 'codicon-modifier-spin'));
      list.append(head);
      if (g.error) list.append(el('div', 'menu-note error', g.error));
      if (g.limit?.fiveHour || g.limit?.weekly) {
        const box = tintBrand(el('div', 'limit-box'), g, g.models[0]?.id);
        box.tabIndex = 0;
        const makeRow = (w, cls) => {
          const pct = Math.max(0, Math.min(100, Number(w.usedPct) || 0));
          const tone = pct >= 90 ? 'bad' : pct >= 75 ? 'warn' : 'ok';
          const rowEl = el('div', `limit-row ${cls}`);
          const track = el('div', 'limit-track');
          const fill = el('div', `limit-fill ${tone}`);
          fill.style.width = `${pct}%`;
          track.append(fill);
          const pctEl = el('span', 'limit-pct', `${pct}%`);
          rowEl.append(el('span', 'limit-lbl', w.label), track, pctEl);
          if (w.reset) rowEl.append(el('span', 'limit-reset', w.reset));
          return rowEl;
        };
        const primary = g.limit.fiveHour ?? g.limit.weekly;
        const secondary = g.limit.fiveHour ? g.limit.weekly : null;
        box.append(makeRow(primary, g.limit.fiveHour ? 'limit-5h' : 'limit-week'));
        if (secondary || g.limit.extra) {
          const hover = el('div', 'limit-hover');
          if (secondary) hover.append(makeRow(secondary, 'limit-week'));
          if (g.limit.extra) hover.append(el('div', 'limit-extra', g.limit.extra));
          box.append(hover);
        }
        list.append(box);
      }
      if (g.note) list.append(el('div', 'menu-note', g.note));
      if (!g.models.length) list.append(el('div', 'menu-empty', g.loading ? 'Loading models…' : 'No models found.'));
      for (const m of models) {
        modelRow(list, g, m, { showProvider: false, checked: isCurrent(current, g, m), onSelect: () => pick(g.kind, m.id) });
        shown++;
      }
    }
    if (query && !shown) list.append(el('div', 'menu-empty', 'No models match.'));
    // A model id the list does not have can still be set, for the open provider page or the current provider.
    const raw = q.value.trim();
    const base = all ? (current ?? state.active) : { kind: modelMenu.tab };
    if (raw && base && base.kind !== 'claudeCode' && groupAllowed(target, base.kind) && !menuGroups().some((g) => g.kind === base.kind && g.models.some((m) => sameModel(m.id, raw)))) {
      menuItem(list, { icon: 'add', title: `Use "${raw}"`, desc: `Set this model id for ${menuGroups().find((g) => g.kind === base.kind)?.label ?? 'the current provider'}.`, onSelect: () => pick(base.kind, raw) });
    }
    if (focused) q.focus();
    modelMenu.menu.place?.();
  }
  function openModelMenu(anchor, target) {
    vscode.postMessage({ type: 'loadModels' });
    openMenu(anchor, (menu) => {
      const box = el('div', 'menu-search');
      const q = el('input');
      q.type = 'search';
      q.placeholder = 'Search models';
      q.setAttribute('aria-label', 'Search models');
      q.maxLength = 256;
      q.addEventListener('input', fillModels);
      q.addEventListener('keydown', (e) => {
        if (e.key !== 'Enter') return;
        e.preventDefault();
        list.querySelector('.menu-item')?.click();
      });
      const refresh = button('action', icon('refresh'), () => vscode.postMessage({ type: 'loadModels', force: true }), 'Load the model lists again');
      box.append(icon('search'), q, refresh);
      const side = el('div', 'mp-side');
      side.setAttribute('role', 'tablist');
      side.setAttribute('aria-label', 'Providers');
      side.setAttribute('aria-orientation', 'vertical');
      const list = el('div', 'menu-list mp-list');
      const body = el('div', 'mp-body');
      body.append(side, list);
      menu.classList.add('searchable', 'model-picker');
      menu.addEventListener('toggle', (e) => { if (e.newState === 'closed' && modelMenu?.menu === menu) modelMenu = null; });
      const scope = el('select', 'model-scope');
      scope.setAttribute('aria-label', 'Apply model selection to');
      menu.append(box);
      if (target === 'main') {
        for (const [value, label] of [['global', 'This chat and new chats'], ['chat', 'This chat only'], ['workspace', 'This workspace']]) scope.add(new Option(label, value));
        const row = el('div','scope-row');
        row.append(scope, button('action', icon('discard'), () => { menu.hidePopover(); vscode.postMessage({type:'resetModel'}); }, 'Use global default for this workspace'));
        menu.append(row);
      }
      menu.append(body);
      modelMenu = { menu, list, side, scope, input: q, target, tab: targetModel(target)?.kind ?? 'all' };
      fillModels();
    });
  }
  modelBtn.addEventListener('click', () => openModelMenu(modelBtn, 'main'));
  nightPlanBtn.addEventListener('click', () => openModelMenu(nightPlanBtn, 'planner'));
  nightLoopBtn.addEventListener('click', () => openModelMenu(nightLoopBtn, 'worker'));
  // ---------- Agent picker: next task runs as the picked custom agent (`@name`), then resets to Default ----------
  const pickAgent = (name) => { state.agent = name; vscode.postMessage({ type: 'selectAgent', name: name ?? '' }); renderToolbar(); };
  const agentDesc = (a) => [a.writes === false ? 'read-only' : '', a.model ? `model ${a.model}` : '', a.description].filter(Boolean).join(' · ');
  let agentMenu = null;
  // Redrawn on each key and when the agent list arrives; the search box stays.
  function fillAgents() {
    if (!agentMenu) return;
    const { list, input: q } = agentMenu;
    const s = q.value.trim().toLowerCase();
    const hit = (a) => !s || [a.name, a.description, a.source, a.model].some((x) => String(x || '').toLowerCase().includes(s));
    const found = agents.filter(hit);
    list.replaceChildren();
    if (!s) menuItem(list, { icon: 'task-x', title: 'Default', desc: 'task-x leads the task and picks subagents itself.', checked: !state.agent, onSelect: () => pickAgent(null) });
    for (const a of found) menuItem(list, { icon: a.writes === false ? 'eye' : 'person', title: a.name, desc: agentDesc(a), checked: state.agent === a.name, onSelect: () => pickAgent(a.name) });
    if (!agents.length) list.append(el('div', 'menu-empty', 'No custom agents. Add one as .claude/agents/<name>.md.'));
    else if (!found.length) list.append(el('div', 'menu-empty', `No agent matches “${q.value.trim()}”.`));
    agentMenu.menu.place?.();
  }
  agentBtn.addEventListener('click', () => {
    vscode.postMessage({ type: 'listSkills' });
    openMenu(agentBtn, (menu) => {
      menu.setAttribute('aria-label', 'Agent');
      menu.classList.add('searchable');
      const box = el('div', 'menu-search');
      const q = el('input');
      q.type = 'search';
      q.placeholder = 'Search agents';
      q.setAttribute('aria-label', 'Search agents');
      q.maxLength = 256;
      q.addEventListener('input', fillAgents);
      q.addEventListener('keydown', (e) => {
        if (e.key !== 'Enter') return;
        e.preventDefault();
        list.querySelector('.menu-item')?.click();
      });
      box.append(icon('search'), q);
      const list = el('div', 'menu-list');
      menu.addEventListener('toggle', (e) => { if (e.newState === 'closed' && agentMenu?.menu === menu) agentMenu = null; });
      menu.append(box, list);
      agentMenu = { menu, list, input: q };
      fillAgents();
    });
  });
  // ---------- Settings dialog: edit mode, Loop Mode, and auto-commit ----------
  const EDIT_MODES = {
    auto: ['rocket', 'Auto', 'Edits, deletes, commands, and tools run without asking. Commands stay in the sandbox.'],
    safe: ['shield', 'Safe', 'Free inside the project. Asks before anything that can write or delete beyond it: installs, git writes, network, outside files, MCP tools, and commands without the sandbox.'],
    ask: ['comment-discussion', 'Ask', 'Asks before every edit, delete, and command.'],
  };
  // Reasoning effort, lowest to highest; the first stop leaves each model at its own default.
  const EFFORTS = [
    ['', 'Default', 'Each model uses its own default effort.', 'circle-large-outline'],
    ['low', 'Low', 'Fastest and cheapest. For simple edits, questions, and subagents.', 'zap'],
    ['medium', 'Medium', 'Less thinking and fewer tokens. Good for routine work.', 'dashboard'],
    ['high', 'High', 'Deeper thinking for most coding work.', 'lightbulb'],
    ['xhigh', 'Extra high', 'More thinking for hard coding and long agent tasks.', 'flame'],
    ['max', 'Max', 'The most thinking, when correctness matters more than cost.', 'rocket'],
  ];
  const effortAt = () => Math.max(0, EFFORTS.findIndex(([k]) => k === (state.effort || '')));
  // A slider for the effort. It sends the value when the user lets go, and the label follows the drag.
  function effortRow(menu) {
    const at = effortAt();
    const row = el('div', 'effort-row');
    const value = el('span', 'effort-value', EFFORTS[at][1]);
    const head = el('div', 'effort-head');
    const lead = icon(EFFORTS[at][3], 'setting-icon effort-icon');
    head.append(lead, el('span', 'title', 'Effort'), value);
    const range = el('input', 'effort-range');
    Object.assign(range, { type: 'range', min: '0', max: String(EFFORTS.length - 1), step: '1', value: String(at) });
    range.dataset.key = 'effort';
    range.setAttribute('aria-label', 'Effort');
    const ticks = el('div', 'effort-ticks');
    ticks.setAttribute('aria-hidden', 'true');
    EFFORTS.forEach(([, label, , ic], i) => {
      const t = el('span', i === at ? 'on' : null);
      t.title = label;
      t.append(icon(ic));
      ticks.append(t);
    });
    const desc = el('div', 'desc effort-desc', EFFORTS[at][2]);
    const show = (i) => {
      value.textContent = EFFORTS[i][1];
      desc.textContent = EFFORTS[i][2];
      lead.className = `codicon codicon-${EFFORTS[i][3]} setting-icon effort-icon`;
      range.style.setProperty('--fill', `${(i / (EFFORTS.length - 1)) * 100}%`);
      range.setAttribute('aria-valuetext', EFFORTS[i][1]);
      [...ticks.children].forEach((t, j) => t.classList.toggle('on', j === i));
    };
    show(at);
    range.addEventListener('input', () => show(+range.value));
    range.addEventListener('change', () => {
      state.effort = EFFORTS[+range.value][0] || null;
      vscode.postMessage({ type: 'selectEffort', effort: EFFORTS[+range.value][0] });
      renderToolbar();
    });
    row.append(head, range, ticks, desc);
    menu.append(row);
    return range;
  }
  // ---------- Chrome chip: auto-appears when Chrome tab(s) are shared; click toggles Chrome per chat tab ----------
  chromeBtn.addEventListener('click', () => vscode.postMessage({ type: 'toggleChrome' }));
  function renderChrome() {
    const c = state.chrome || { on: false, connected: false, paused: false, sharedTabs: [] };
    const tabs = Array.isArray(c.sharedTabs) ? c.sharedTabs : [];
    const active = c.connected && !c.paused && tabs.length > 0;
    chromeBtn.hidden = !active;
    if (!active) return;
    const on = !!c.on;
    chromeBtn.dataset.state = on ? 'on' : 'off';
    chromeBtn.setAttribute('aria-pressed', String(on));
    const first = tabs[0];
    const shortTitle = (first.title || first.url || 'Chrome tab').slice(0, 22);
    const label = tabs.length === 1 ? shortTitle : `${tabs.length} Chrome tabs`;
    chromeBtn.replaceChildren(icon('globe'), el('span', 'text', label));
    const list = tabs.map((t) => `${t.title || '(untitled)'} — ${t.url}`).join('\n');
    chromeBtn.title = on
      ? `Chrome mode on for this tab (click to turn off for this tab):\n${list}`
      : `Chrome mode off for this tab (click to use shared Chrome tab${tabs.length > 1 ? 's' : ''}):\n${list}`;
    chromeBtn.setAttribute('aria-label', chromeBtn.title);
  }
  effortBtn.setAttribute('aria-haspopup', 'dialog');
  effortBtn.addEventListener('click', () => {
    openMenu(effortBtn, (menu) => {
      menu.classList.add('settings-menu', 'effort-menu');
      menu.setAttribute('role', 'dialog');
      menu.setAttribute('aria-label', 'Effort');
      effortRow(menu);
    });
    document.querySelector('.effort-menu .effort-range')?.focus();
  });
  // ---------- Tools chip: one card, sections on the left (MCP, Tools, Skills), their list on the right ----------
  let mcpServers = null, toolList = null, capsMenu = null, capsTab = 'mcp', capsQuery = '';
  // The search box filters every section by name and description.
  const capsHit = (...xs) => { const q = capsQuery.trim().toLowerCase(); return !q || xs.some((x) => String(x || '').toLowerCase().includes(q)); };
  const capsNone = (pane) => pane.append(el('div', 'menu-empty', `Nothing matches “${capsQuery.trim()}”.`));
  // The server's connect button: what it does follows the server's state.
  function mcpConnect(s) {
    const busy = s.enabled && !s.running && !s.error && !s.onDemand;
    const on = s.enabled && s.running;
    const [label, ic, title] = busy ? ['Connecting…', 'loading', 'The server is starting']
      : on ? ['Disconnect', 'debug-disconnect', s.signedIn ? `Sign out of ${s.name} and stop it` : `Stop ${s.name} and turn it off`]
      : ['Connect', 'plug', !s.enabled ? `Turn ${s.name} on and start it` : s.authRequired ? `Sign in to ${s.name} in the browser` : s.onDemand ? `Start ${s.name} now (otherwise starts on demand)` : `Start ${s.name} again`];
    const b = button(`mcp-connect${on ? ' off' : ''}`, [icon(ic, busy ? 'codicon-modifier-spin' : ''), el('span', null, label)], () => {
      b.disabled = true;
      vscode.postMessage({ type: 'mcpAction', action: on ? 'disconnect' : 'connect', name: s.name });
    }, title);
    b.dataset.key = `mcpc-${s.name}`;
    b.disabled = busy;
    return b;
  }
  const TOOL_GROUPS = [['read', 'Read and search'], ['write', 'Edit files'], ['delete', 'Delete'], ['execute', 'Run commands'], ['install', 'Install'], ['gitWrite', 'Git'], ['network', 'Web and browser'], ['external', 'Outside the project']];
  const CAPS_TABS = [['mcp', 'plug', 'MCP'], ['tools', 'tools', 'Tools'], ['skills', 'symbol-event', 'Skills']];
  // The chip: servers on, tools turned off, and red when a server fails.
  function renderCapsChip() {
    const servers = (mcpServers || []).filter((s) => s.enabled);
    const bad = servers.filter((s) => s.error).length;
    const off = (toolList || []).filter((t) => !t.on).length;
    mcpBtn.dataset.state = bad ? 'bad' : off ? 'off' : servers.some((s) => s.running) ? 'ok' : 'idle';
    const badges = [...(mcpServers ? [el('span', 'caps-badge', `${servers.length} MCP`)] : []), ...(off ? [el('span', 'caps-badge off', `−${off}`)] : [])];
    mcpBtn.replaceChildren(icon('tools'), el('span', 'text', 'Tools'), ...badges, icon('chevron-down'));
    mcpBtn.title = [`MCP servers: ${servers.length} on${bad ? `, ${bad} failing` : ''}`, off ? `${off} tool${off > 1 ? 's' : ''} off for these chats` : 'all tools on', 'Click for MCP servers, tools, and skills.'].join('. ');
    mcpBtn.setAttribute('aria-label', mcpBtn.title);
  }
  const renderMcpChip = renderCapsChip, renderToolsChip = renderCapsChip;
  function mcpPane(pane) {
    const head = el('div', 'mp-head caps-head');
    head.append(el('span', 'caps-title', 'MCP servers'));
    const acts = el('span', 'mcp-head-tools');
    acts.append(
      button('action', icon('refresh'), () => { mcpServers = null; fillCaps(); vscode.postMessage({ type: 'mcpAction', action: 'reload' }); }, 'Reload: read Claude, its plugins, VS Code, and Copilot again'),
      button('action', icon('add'), () => vscode.postMessage({ type: 'mcpAction', action: 'add' }), 'Add a server in task-x.mcpServers'),
      button('action', icon('list-tree'), () => vscode.postMessage({ type: 'mcpAction', action: 'details' }), 'Show every server with its tools'),
    );
    head.append(acts);
    pane.append(head);
    if (!mcpServers) return void pane.append(el('div', 'menu-empty', 'Loading servers…'));
    if (!mcpServers.length) return void pane.append(el('div', 'menu-empty', 'No MCP servers found in Claude Code, Claude Desktop, VS Code, Copilot CLI, or task-x.mcpServers.'));
    // One group per place the servers came from.
    const groups = new Map();
    for (const s of mcpServers.filter((x) => capsHit(x.name, x.origin, x.error))) groups.set(s.origin, [...(groups.get(s.origin) || []), s]);
    if (!groups.size) return void capsNone(pane);
    for (const [origin, list] of groups) {
      menuHeader(pane, origin);
      for (const s of list) {
        const cliAuth = Array.isArray(s.cliAuth) ? s.cliAuth : [];
        const needCli = s.enabled ? cliAuth.filter((a) => a.state === 'needsAuth') : [];
        const baseSt = !s.enabled ? 'Off' : s.authRequired ? 'Needs sign-in' : s.error ? 'Failed' : s.running ? `${s.tools} tool${s.tools === 1 ? '' : 's'}` : s.onDemand ? (s.tools ? `${s.tools} tool${s.tools === 1 ? '' : 's'} · standby` : 'Standby (on demand)') : 'Starting…';
        const st = needCli.length ? `${baseSt} · ${needCli.map((a) => a.label).join(', ')} needs auth` : baseSt;
        const line = el('div', 'mcp-line');
        pane.append(line);
        toggleRow(line, {
          key: `mcp-${s.name}`, ic: s.error && s.enabled ? 'error' : 'server-process', title: s.name, on: s.enabled,
          desc: s.enabled && s.error ? `${st}: ${s.error}` : st,
          onToggle: (v) => { s.enabled = v; vscode.postMessage({ type: 'mcpAction', action: 'toggle', name: s.name, enable: v }); renderCapsChip(); fillCaps(); },
        });
        const row = line.lastElementChild;
        row.classList.add('mcp-row');
        row.dataset.state = !s.enabled ? 'off' : s.error ? 'bad' : s.running ? 'ok' : 'idle';
        line.append(mcpConnect(s));
        if (needCli.length) {
          const authBar = el('div', 'mcp-cli-auth-row');
          for (const a of cliAuth) {
            if (a.state === 'needsAuth') {
              const btn = button('mcp-cli-auth', [icon('key'), el('span', null, `${a.label} authenticate`)], () => {
                vscode.postMessage({ type: 'mcpAction', action: 'cliAuth', name: s.name, cli: a.cli, cliServerName: a.serverName });
              }, `Authenticate ${s.name} in ${a.label}`);
              btn.dataset.key = `mcpauth-${s.name}-${a.cli}`;
              authBar.append(btn);
            } else {
              const ok = el('span', 'mcp-cli-ok');
              ok.append(icon('check'), el('span', null, a.label));
              ok.title = `${s.name} is authenticated in ${a.label}`;
              authBar.append(ok);
            }
          }
          pane.append(authBar);
        }
      }
    }
  }
  function toolsPane(pane) {
    const head = el('div', 'mp-head caps-head');
    head.append(el('span', 'caps-title', 'Built-in tools for these chats'));
    pane.append(head);
    if (!toolList) return void pane.append(el('div', 'menu-empty', 'Loading tools…'));
    if (!toolList.some((t) => capsHit(t.name, t.description))) return void capsNone(pane);
    for (const [perm, title] of TOOL_GROUPS) {
      const list = toolList.filter((t) => t.permission === perm && capsHit(t.name, t.description, title));
      if (!list.length) continue;
      menuHeader(pane, title);
      for (const t of list) {
        toggleRow(pane, {
          key: `tool-${t.name}`, ic: 'symbol-method', title: t.name, desc: t.description, on: t.on,
          onToggle: (v) => { t.on = v; vscode.postMessage({ type: 'toggleTool', name: t.name, on: v }); renderCapsChip(); fillCaps(); },
        });
        pane.lastElementChild.classList.add('tool-row');
      }
    }
  }
  // Skills: call one (puts /name in the input), or open its file.
  function skillsPane(pane) {
    const head = el('div', 'mp-head caps-head');
    head.append(el('span', 'caps-title', 'Skills'));
    const acts = el('span', 'mcp-head-tools');
    acts.append(button('action', icon('add'), () => { capsMenu?.hidePopover(); vscode.postMessage({ type: 'slashAction', action: 'newSkill' }); }, 'New skill in .claude/skills'));
    head.append(acts);
    pane.append(head);
    if (!skills) return void pane.append(el('div', 'menu-empty', 'Loading skills…'));
    if (!skills.length) return void pane.append(el('div', 'menu-empty', 'No skills found. Add them under .github/skills, .claude/skills, or ~/.claude/skills.'));
    const shown = skills.filter((s) => capsHit(s.name, s.description, s.source));
    if (!shown.length) return void capsNone(pane);
    for (const s of shown) {
      const b = el('button', 'menu-item setting-row skill-row');
      b.type = 'button';
      b.dataset.key = `skill-${s.name}`;
      const text = el('span', 'setting-text');
      text.append(el('span', 'title', `/${s.name}`), el('span', 'desc', [s.source, s.description].filter(Boolean).join(' · ')));
      const view = s.view != null ? button('action', icon('go-to-file'), (e) => { e.stopPropagation(); vscode.postMessage({ type: 'slashAction', action: 'view', key: s.view }); }, 'Open the skill file') : el('span');
      b.append(icon('symbol-event', 'setting-icon'), text, view);
      b.title = `Use /${s.name}`;
      b.addEventListener('click', () => {
        capsMenu?.hidePopover();
        input.value = `/${s.name} ${input.value.replace(/^\/\S*\s*/, '')}`;
        autosize();
        input.focus();
      });
      pane.append(b);
    }
  }
  function fillCaps() {
    if (!capsMenu) return;
    const menu = capsMenu;
    const focus = document.activeElement?.dataset.key;
    const caret = document.activeElement?.selectionStart;
    const scroll = menu.querySelector('.caps-pane')?.scrollTop ?? 0;
    menu.replaceChildren();
    const body = el('div', 'mp-body caps-body');
    const side = el('div', 'mp-side');
    side.setAttribute('role', 'tablist');
    side.setAttribute('aria-label', 'Sections');
    const count = { mcp: (mcpServers || []).filter((s) => s.enabled).length, tools: (toolList || []).filter((t) => t.on).length, skills: (skills || []).length };
    for (const [key, ic, label] of CAPS_TABS) {
      const t = button('mp-prov', [icon(ic), el('span', 'mp-name', label), el('span', 'mp-count', String(count[key] || ''))], () => { if (capsTab !== key) { capsTab = key; menu.querySelector('.caps-pane')?.scrollTo(0, 0); } fillCaps(); }, label);
      t.setAttribute('role', 'tab');
      t.dataset.key = `caps-${key}`;
      t.setAttribute('aria-selected', String(key === capsTab));
      side.append(t);
    }
    // The right side: a search box that stays on top, and the list under it, which scrolls alone.
    const main = el('div', 'caps-main');
    const box = el('div', 'menu-search caps-search');
    const q = el('input');
    Object.assign(q, { type: 'search', value: capsQuery, placeholder: `Search ${CAPS_TABS.find(([k]) => k === capsTab)[2]}…`, spellcheck: false });
    q.dataset.key = 'caps-search';
    q.setAttribute('aria-label', 'Search MCP servers, tools, and skills');
    box.append(icon('search'), q);
    const pane = el('div', 'mp-list caps-pane');
    pane.setAttribute('role', 'tabpanel');
    const renderPane = () => { pane.replaceChildren(); ({ mcp: mcpPane, tools: toolsPane, skills: skillsPane })[capsTab](pane); };
    q.addEventListener('input', () => { capsQuery = q.value; renderPane(); pane.scrollTop = 0; });
    q.addEventListener('keydown', (e) => { if (e.key === 'Escape' && q.value) { e.stopPropagation(); e.preventDefault(); q.value = ''; capsQuery = ''; renderPane(); } });
    renderPane();
    main.append(box, pane);
    body.append(side, main);
    menu.append(body);
    pane.scrollTop = scroll;
    const back = focus ? menu.querySelector(`[data-key="${CSS.escape(focus)}"]`) : null;
    back?.focus();
    if (back === q && Number.isInteger(caret)) q.setSelectionRange(caret, caret);
    menu.place?.();
  }
  const fillMcp = fillCaps, fillTools = fillCaps;
  mcpBtn.setAttribute('aria-haspopup', 'dialog');
  mcpBtn.addEventListener('click', () => {
    openMenu(mcpBtn, (menu) => {
      menu.classList.add('settings-menu', 'model-picker', 'caps-menu');
      menu.setAttribute('role', 'dialog');
      menu.setAttribute('aria-label', 'MCP servers, tools, and skills');
      menu.addEventListener('toggle', (e) => { if (e.newState === 'closed' && capsMenu === menu) capsMenu = null; });
      capsMenu = menu;
      fillCaps();
    });
    capsMenu?.querySelector('.caps-search input')?.focus();
    vscode.postMessage({ type: 'listMcp' });
    vscode.postMessage({ type: 'listTools' });
    vscode.postMessage({ type: 'listSkills' });
  });
  renderCapsChip();
  vscode.postMessage({ type: 'listMcp' });
  vscode.postMessage({ type: 'listTools' });
  vscode.postMessage({ type: 'listSkills' });
  let settingsMenu = null;
  function toggleRow(menu, { key, ic, title, desc, on, disabled, onToggle }) {
    const b = el('button', 'menu-item setting-row');
    b.type = 'button';
    b.dataset.key = key;
    b.setAttribute('role', 'menuitemcheckbox');
    b.setAttribute('aria-checked', String(!!on));
    b.disabled = !!disabled;
    const text = el('span', 'setting-text');
    text.append(el('span', 'title', title), el('span', 'desc', desc));
    const sw = el('span', 'setting-switch');
    sw.setAttribute('aria-hidden', 'true');
    b.append(icon(ic, 'setting-icon'), text, sw);
    b.addEventListener('click', () => onToggle(!on));
    menu.append(b);
  }
  // A setting that is a model: opens the model picker for that role.
  function modelRowSetting(menu, target, ic, title, desc, fallback) {
    const picked = targetModel(target);
    const b = el('button', 'menu-item setting-row model-setting');
    b.type = 'button';
    b.dataset.key = `model-${target}`;
    b.setAttribute('aria-haspopup', 'menu');
    const text = el('span', 'setting-text');
    text.append(el('span', 'title', title), el('span', 'desc', desc));
    const value = el('span', `setting-value${picked ? '' : ' unset'}`, picked?.model || fallback);
    value.title = picked ? `${picked.model} (${picked.kind})` : `Not set: ${fallback}`;
    b.append(icon(ic, 'setting-icon'), text, value);
    b.addEventListener('click', () => openModelMenu(settingsBtn, target));
    menu.append(b);
  }
  function fillSettings() {
    if (!settingsMenu) return;
    const menu = settingsMenu;
    const focus = document.activeElement?.dataset.key;
    menu.replaceChildren();
    const head = el('div', 'settings-head');
    head.append(icon('settings-gear'), el('span', null, 'Chat settings'));
    menu.append(head);
    menuHeader(menu, 'Edit mode');
    const seg = el('div', 'seg');
    seg.setAttribute('role', 'radiogroup');
    seg.setAttribute('aria-label', 'Edit mode');
    const cur = EDIT_MODES[state.editMode] ? state.editMode : 'auto';
    for (const [key, [ic, label]] of Object.entries(EDIT_MODES)) {
      const b = el('button', `menu-item seg-btn ${key}`);
      b.type = 'button';
      b.dataset.key = `mode-${key}`;
      b.setAttribute('role', 'menuitemradio');
      b.setAttribute('aria-checked', String(key === cur));
      b.append(icon(ic), el('span', null, label));
      b.addEventListener('click', () => {
        state.editMode = key;
        vscode.postMessage({ type: 'selectEditMode', mode: key });
        renderToolbar();
        fillSettings();
      });
      seg.append(b);
    }
    menu.append(seg, el('div', `settings-desc ${cur}`, EDIT_MODES[cur][2]));
    if (cur === 'auto') {
      const owned = state.ownsWorkspace === true;
      toggleRow(menu, {
        key: 'outside', ic: 'go-to-file', title: 'Allow outside edit',
        on: owned && state.outsideEditWanted === true, disabled: !owned,
        desc: !owned
          ? 'Off: you do not own this workspace, so edits stay inside it.'
          : state.outsideEditWanted
            ? 'On: in Auto, files outside the project that you own can be edited. .git and system paths stay closed.'
            : 'Off: edits stay inside the project. Turn on to edit files outside it that you own.',
        onToggle: (v) => { state.outsideEditWanted = v; state.allowOutsideEdit = v; vscode.postMessage({ type: 'selectOutsideEdit', enabled: v }); fillSettings(); },
      });
    }
    menuHeader(menu, 'Models');
    modelRowSetting(menu, 'refine', 'sparkle', 'Refine model', 'Rewrites your prompt with the sparkle button.', 'routed or chat model');
    modelRowSetting(menu, 'helper', 'zap', 'Loop model', 'A small, cheap model for file summaries and research subagents.', 'chat model');
    menuHeader(menu, 'Options');
    toggleRow(menu, {
      key: 'loop', ic: 'sync', title: 'Loop Mode', on: state.night,
      desc: 'A request that fails, stalls, or stops runs again until it finishes. The Think model splits it into todo.md; the Loop model works one item at a time.',
      onToggle: (v) => { state.night = v; vscode.postMessage({ type: 'selectNight', enabled: v }); renderToolbar(); fillSettings(); },
    });
    toggleRow(menu, {
      key: 'commit', ic: 'git-commit', title: 'Auto-commit', on: state.autoCommit || state.night, disabled: state.night,
      desc: state.night ? 'Always on in Loop Mode: each todo item is committed.' : 'Commit the files each task changes when the task ends.',
      onToggle: (v) => { state.autoCommit = v; vscode.postMessage({ type: 'selectAutoCommit', enabled: v }); fillSettings(); },
    });
    toggleRow(menu, {
      key: 'sandbox', ic: state.sandbox === false ? 'unlock' : 'lock', title: 'Sandbox', on: state.sandbox !== false,
      desc: state.sandbox === false
        ? 'Off: commands, scripts, and HTTP fetches (curl, wget) can write anywhere your user can. In Safe mode each command asks first.'
        : 'Commands, scripts, and HTTP fetches (curl, wget) run in the OS sandbox: they write only in the project, temp folders, and build caches. Network stays on.',
      onToggle: (v) => { state.sandbox = v; vscode.postMessage({ type: 'selectSandbox', enabled: v }); renderToolbar(); fillSettings(); },
    });
    if (Array.isArray(state.cliEngines) && state.cliEngines.length) {
      menuHeader(menu, 'CLI agents (global)');
      for (const cli of state.cliEngines) {
        toggleRow(menu, {
          key: `cli-${cli.id}`,
          ic: cli.icon || 'terminal',
          title: cli.label,
          on: cli.enabled !== false,
          desc: cli.enabled !== false
            ? 'On for all VS Code windows: shown in the model menu and Limits tab.'
            : 'Off for all VS Code windows: skipped completely (no CLI probing or polling).',
          onToggle: (v) => {
            state.cliEngines = state.cliEngines.map((c) => (c.id === cli.id ? { ...c, enabled: v } : c));
            vscode.postMessage({ type: 'toggleCliEngine', id: cli.id, enabled: v });
            fillSettings();
          },
        });
      }
    }
    // Redrawing keeps focus on the control the user was on.
    if (focus) menu.querySelector(`[data-key="${CSS.escape(focus)}"]`)?.focus();
    menu.place?.();
  }
  settingsBtn.setAttribute('aria-haspopup', 'dialog');
  settingsBtn.addEventListener('click', () => {
    openMenu(settingsBtn, (menu) => {
      menu.classList.add('settings-menu');
      menu.setAttribute('role', 'dialog');
      menu.setAttribute('aria-label', 'Chat settings');
      menu.addEventListener('toggle', (e) => { if (e.newState === 'closed' && settingsMenu === menu) settingsMenu = null; });
      settingsMenu = menu;
      fillSettings();
    });
  });

  // ---------- Inline image output previews (Markdown `![alt](src)` and tool-generated images) ----------
  const imageCache = new Map();
  let imgSeq = 0;
  function imageCard(src, alt = '') {
    const clean = String(src || '').trim();
    const isData = /^data:image\/(?:png|jpe?g|gif|webp|svg\+xml);base64,/i.test(clean);
    const cached = isData ? clean : imageCache.get(clean);
    const id = `img-${++imgSeq}`;
    const box = el('div', 'img-preview' + (cached ? '' : ' loading'));
    box.dataset.id = id;
    box.dataset.src = clean;
    const frame = el('div', 'img-frame');
    const img = el('img');
    img.alt = alt || clean.split('/').pop() || 'Image';
    if (cached) img.src = cached;
    img.addEventListener('click', () => {
      if (isData) box.classList.toggle('expanded');
      else vscode.postMessage({ type: 'openImage', src: clean });
    });
    frame.append(img);
    if (!cached) frame.append(el('span', 'img-status', 'Loading image…'));
    const bar = el('div', 'img-bar');
    const label = alt || (isData ? 'Generated image' : clean.split(/[\\/]/).pop() || 'Image');
    const name = el('span', 'img-name', label);
    name.title = isData ? label : clean;
    bar.append(
      icon('file-media'), name, el('span', 'spacer'),
      button('action', icon('color-mode'), () => box.classList.toggle('dark'), 'Switch between a light and a dark background'),
      ...(!isData ? [button('btn small secondary', [icon('go-to-file'), 'Open'], () => vscode.postMessage({ type: 'openImage', src: clean }), `Open ${label}`)] : []),
    );
    box.append(frame, bar);
    if (!cached) vscode.postMessage({ type: 'loadImage', id, src: clean });
    return box;
  }

  // ---------- Markdown (fenced code, images, inline code, links, bold, italic, strikethrough, highlights, headings, lists, task lists, hr, callouts) ----------
  // Inline: `code`, [label](url-or-file), **bold**, ~~strike~~, ==highlight==, (recommended) badge, *italic*, _italic_.
  const INLINE = /(`[^`\n]+`|\[[^\]\n]+\]\((?:https?:\/\/|file:\/\/|\/|\.\.?\/|[\w.-]+\/|[\w.-]+\.[a-z0-9]{1,10})[^)\s]*\)|\*\*[^*\n]+\*\*|~~[^~\n]+~~|==[^=\n]+==|\*\((?:recommended|suggested)\)\*|\((?:recommended|suggested)\)|(?<![\w*])\*[^*\s][^*\n]*\*(?![\w*])|(?<![\w_])_[^_\s][^_\n]*_(?![\w_]))/gi;
  function renderInline(parent, text, opts = {}) {
    // In a question card, the opening question of a paragraph or item stands out.
    const q = opts.ask ? text.match(/^[^.!?\n]{3,240}\?(?=\s|$)/) : null;
    if (q) {
      const s = el('span', 'md-ask');
      renderInline(s, q[0]);
      parent.append(s);
      text = text.slice(q[0].length);
    }
    let last = 0;
    for (const m of text.matchAll(INLINE)) {
      if (m.index > last) parent.append(text.slice(last, m.index));
      const t = m[0];
      if (t.startsWith('`')) parent.append(el('code', null, t.slice(1, -1)));
      else if (t.startsWith('[')) {
        const lm = /^\[([^\]\n]+)\]\(([^)\s]+)\)$/i.exec(t);
        if (lm) {
          const a = el('a', 'md-link');
          a.href = '#';
          a.title = lm[2];
          renderInline(a, lm[1]);
          a.addEventListener('click', (e) => { e.preventDefault(); vscode.postMessage({ type: 'openLink', href: lm[2] }); });
          parent.append(a);
        } else parent.append(t);
      } else if (/^\*?\((?:recommended|suggested)\)\*?$/i.test(t)) parent.append(el('span', 'md-badge', t.replace(/[*()]/g, '').replace(/^./, (c) => c.toUpperCase())));
      else if (t.startsWith('**')) {
        const s = el('strong');
        renderInline(s, t.slice(2, -2));
        parent.append(s);
      } else if (t.startsWith('~~')) {
        const s = el('del');
        renderInline(s, t.slice(2, -2));
        parent.append(s);
      } else if (t.startsWith('==')) parent.append(el('mark', 'md-mark', t.slice(2, -2)));
      else {
        const s = el('em');
        renderInline(s, t.slice(1, -1));
        parent.append(s);
      }
      last = m.index + t.length;
    }
    if (last < text.length) parent.append(text.slice(last));
  }
  // Callout cards: GitHub alerts (`> [!WARNING]`), and sections whose heading asks the user for
  // something or flags a risk. Each kind has its own colour and icon.
  const CALLOUTS = {
    note: ['info', 'Note'], tip: ['lightbulb', 'Tip'], important: ['star-full', 'Important'],
    warning: ['warning', 'Warning'], caution: ['error', 'Caution'], question: ['question', 'Your input needed'],
  };
  const CALLOUT_ALIAS = { decision: 'question', ask: 'question', confirm: 'question', danger: 'caution', risk: 'warning', info: 'note' };
  const ASK_HEADING = /\b(?:need(?:s|ed)? from you|to confirm|please (?:confirm|choose|decide)|your (?:call|decision|input)|decisions? (?:needed|for you)|questions? for you|open questions|action (?:required|needed)|next steps? for you)\b/i;
  const WARN_HEADING = /\b(?:constraint|caveat|warning|risks?|heads[- ]up|security|breaking|gotcha|watch out|flag(?:ging)?)\b/i;
  function calloutKind(raw) {
    const k = raw.toLowerCase();
    return CALLOUTS[k] ? k : CALLOUT_ALIAS[k] || 'note';
  }
  function callout(kind, title) {
    const card = el('div', `md-callout ${kind}`);
    const head = el('div', 'md-callout-head');
    head.append(icon(CALLOUTS[kind][0]));
    const t = el('span', 'md-callout-title');
    renderInline(t, title || CALLOUTS[kind][1]);
    head.append(t);
    const body = el('div', 'md-callout-body');
    card.append(head, body);
    return { card, body };
  }
  // A list item: bullets (- * +), numbers (1. 1)), letters (a. a) (a) A.), with its indent and text.
  const LIST_ITEM = /^(\s*)([-*+]|\d{1,3}[.)]|\(\d{1,3}\)|[a-zA-Z][.)]|\([a-zA-Z]\))\s+(.*)$/;
  // What kind of list a marker starts: tag, type, and the first number (letters count a=1).
  function listKind(marker) {
    const m = marker.replace(/[().]/g, '');
    if (/^[-*+]$/.test(m)) return { tag: 'ul', type: '', start: 1 };
    if (/^\d+$/.test(m)) return { tag: 'ol', type: '1', start: Number(m) };
    return { tag: 'ol', type: m === m.toUpperCase() ? 'A' : 'a', start: m.toLowerCase().charCodeAt(0) - 96 };
  }
  function renderMarkdown(container, text, streaming = false) {
    const frag = document.createDocumentFragment();
    const lines = text.replace(/\r\n?/g, '\n').split('\n');
    // Open lists, outermost first: { indent, tag, type, el, li }. A deeper item nests in the last item.
    const stack = [];
    let para = [];
    // Where blocks go: the message, or the card of the section being read.
    let out = frag, ask = false;
    const flush = () => { if (para.length) { const p = el('p'); renderInline(p, para.join('\n'), { ask }); out.append(p); para = []; } };
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (/^\s*(?:[-*_]\s*){3,}$/.test(line)) {
        flush(); stack.length = 0;
        out.append(el('hr', 'md-hr'));
        continue;
      }
      const imgLine = /^\s*!\[([^\]\n]*)\]\(([^)\s]+)\)\s*$/.exec(line);
      if (imgLine) {
        flush(); stack.length = 0;
        out.append(imageCard(imgLine[2], imgLine[1]));
        continue;
      }
      const quote = line.match(/^\s*>\s?(.*)$/);
      if (quote) {
        flush(); stack.length = 0;
        const body = [quote[1]];
        for (; i + 1 < lines.length && /^\s*>/.test(lines[i + 1]); i++) body.push(lines[i + 1].replace(/^\s*>\s?/, ''));
        const alert = body[0].match(/^\[!(\w+)\][ \t]*(.*)$/);
        if (alert) {
          const kind = calloutKind(alert[1]);
          const { card, body: inner } = callout(kind, alert[2].trim());
          renderMarkdown(inner, body.slice(1).join('\n'));
          if (kind === 'question') inner.querySelectorAll(':scope > p, li').forEach((n) => markAsk(n));
          out.append(card);
        } else {
          const bq = el('blockquote', 'md-quote');
          renderMarkdown(bq, body.join('\n'));
          out.append(bq);
        }
        continue;
      }
      const fence = line.match(/^\s*(`{3,}|~{3,})(.*)$/);
      if (fence) {
        flush(); stack.length = 0;
        const body = [];
        let closed = false;
        for (i++; i < lines.length; i++) {
          if (lines[i].trim().startsWith(fence[1])) { closed = true; break; }
          body.push(lines[i]);
        }
        const code = body.join('\n');
        const lang = fence[2].trim().split(/\s/)[0] || '';
        if (/^(?:task-x|anvil)-findings$/.test(fence[2].trim())) { frag.append(findingsChip(code)); continue; }
        if (isDiagramBlock(lang, code)) {
          out.append(diagramCard(code, closed));
          continue;
        }
        const wrap = el('div', 'code'), head = el('div', 'code-head');
        head.append(el('span', null, fence[2].trim() || 'code'));
        const copy = button('action', icon('copy'), () => navigator.clipboard.writeText(code).then(() => {
          copy.replaceChildren(icon('check')); setTimeout(() => copy.replaceChildren(icon('copy')), 1200);
        }), 'Copy');
        head.append(copy);
        const pre = el('pre');
        pre.append(highlight(code, lang, streaming && !closed));
        wrap.append(head, pre);
        out.append(wrap);
        continue;
      }
      const inlineDiagram = matchInlineDiagram(lines, i);
      if (inlineDiagram) {
        if (inlineDiagram.before) para.push(inlineDiagram.before);
        flush(); stack.length = 0;
        out.append(diagramCard(inlineDiagram.code, inlineDiagram.closed));
        if (inlineDiagram.after) para.push(inlineDiagram.after);
        i = inlineDiagram.end;
        continue;
      }
      // A table: a row of cells, then a line of dashes (`|---|:--:|`) that also sets each column's alignment.
      if (line.includes('|') && i + 1 < lines.length && isTableRule(lines[i + 1])) {
        flush(); stack.length = 0;
        const align = cells(lines[i + 1]).map((c) => (/^:-+:$/.test(c) ? 'center' : /-:$/.test(c) ? 'right' : /^:/.test(c) ? 'left' : ''));
        const wrap = el('div', 'md-table-wrap');
        const table = el('table', 'md-table');
        const row = (text, tag) => {
          const tr = el('tr');
          cells(text).forEach((c, k) => {
            const td = el(tag);
            if (align[k]) td.style.textAlign = align[k];
            renderInline(td, c);
            tr.append(td);
          });
          return tr;
        };
        const thead = el('thead');
        thead.append(row(line, 'th'));
        const tbody = el('tbody');
        for (i += 2; i < lines.length && lines[i].includes('|') && lines[i].trim(); i++) tbody.append(row(lines[i], 'td'));
        i--;
        table.append(thead, tbody);
        wrap.append(table);
        out.append(wrap);
        continue;
      }
      // A heading, or a line that is only bold text, starts a section; a section that asks the
      // user something or flags a risk becomes a card until the next heading.
      const h = line.match(/^(#{1,6})\s+(.*)$/) || line.match(/^\s*()\*\*([^*\n]{2,80})\*\*:?\s*$/);
      const li = line.match(LIST_ITEM);
      if (h) {
        flush(); stack.length = 0; out = frag; ask = false;
        const title = h[2].trim().replace(/:$/, '');
        const kind = ASK_HEADING.test(title) ? 'question' : WARN_HEADING.test(title) ? 'warning' : null;
        if (kind) {
          const { card, body } = callout(kind, title);
          frag.append(card);
          out = body;
          ask = kind === 'question';
        } else {
          const e = el(h[1] ? 'h' + Math.min(6, h[1].length + 2) : 'h4');
          renderInline(e, title);
          frag.append(e);
        }
      } else if (li) {
        flush();
        const kind = listKind(li[2]);
        let indent = li[1].replace(/\t/g, '    ').length;
        // Letter options written at the depth of a numbered item ("1. Pages" then "a) Home") are its sub-items.
        if ((kind.type === 'a' || kind.type === 'A') && stack.some((s) => s.indent === indent && s.type === '1')) indent += 2;
        // Close lists deeper than this item; a different kind at the same depth starts a new list.
        while (stack.length && stack[stack.length - 1].indent > indent) stack.pop();
        let top = stack[stack.length - 1];
        if (top && top.indent === indent && (top.tag !== kind.tag || top.type !== kind.type)) {
          stack.pop();
          top = stack[stack.length - 1];
        }
        if (!top || top.indent < indent) {
          const l = el(kind.tag);
          if (kind.type && kind.type !== '1') l.type = kind.type;
          if (kind.tag === 'ol' && kind.start > 1) l.start = kind.start;
          (top?.li ?? out).append(l);
          top = { indent, tag: kind.tag, type: kind.type, el: l, li: null };
          stack.push(top);
        }
        const e = el('li');
        const task = /^\[([ xX])\]\s+(.*)$/.exec(li[3]);
        if (task) {
          const done = task[1].toLowerCase() === 'x';
          e.classList.add('md-task', done ? 'done' : 'open');
          e.append(icon(done ? 'pass-filled' : 'circle-large-outline'));
          const span = el('span');
          renderInline(span, task[2], { ask });
          e.append(span);
        } else {
          renderInline(e, li[3], { ask });
        }
        if (/\((?:recommended|suggested)\)/i.test(li[3])) e.classList.add('md-recommended');
        top.el.append(e);
        top.li = e;
      } else if (!line.trim()) {
        flush();
        // A blank line between items keeps the list; anything else after it ends the list.
        const next = lines.slice(i + 1).find((l) => l.trim());
        if (!next || !(LIST_ITEM.test(next) || (stack.length && /^\s+\S/.test(next)))) stack.length = 0;
      } else if (stack.length && /^\s+\S/.test(line)) {
        // An indented line under an item continues that item.
        const last = stack[stack.length - 1].li;
        last.append(el('br'));
        renderInline(last, line.trim(), { ask });
      } else { stack.length = 0; para.push(line); }
    }
    flush();
    container.replaceChildren(frag);
  }
  // The cells of a table row: split at | outside `code`, without the outer pipes. \| is a literal pipe.
  function cells(line) {
    const out = [];
    let cur = '', code = false;
    const s = line.trim().replace(/^\|/, '').replace(/(?<!\\)\|$/, '');
    for (let k = 0; k < s.length; k++) {
      const c = s[k];
      if (c === '\\' && s[k + 1] === '|') { cur += '|'; k++; continue; }
      if (c === '`') code = !code;
      if (c === '|' && !code) { out.push(cur.trim()); cur = ''; continue; }
      cur += c;
    }
    out.push(cur.trim());
    return out;
  }
  const isTableRule = (line) => line.includes('|') && /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(line);
  // Marks the opening question of a rendered paragraph or item (alert cards render their body first).
  function markAsk(node) {
    const first = node.firstChild;
    if (first?.nodeType !== Node.TEXT_NODE) return;
    const q = first.textContent.match(/^[^.!?\n]{3,240}\?(?=\s|$)/);
    if (!q) return;
    const s = el('span', 'md-ask', q[0]);
    first.textContent = first.textContent.slice(q[0].length);
    node.insertBefore(s, first);
  }
  // ---------- Mermaid diagrams ----------
  const MERMAID_HEADER = /^(?:sequenceDiagram|flowchart(?:\s|$)|graph(?:\s|$)|classDiagram(?:-v2)?(?:\s|$)|stateDiagram(?:-v2)?(?:\s|$)|erDiagram(?:\s|$)|gantt(?:\s|$)|pie(?:\s|$)|gitGraph(?:\s|$)|journey(?:\s|$)|mindmap(?:\s|$)|timeline(?:\s|$)|quadrantChart(?:\s|$)|requirementDiagram(?:\s|$)|C4(?:Context|Container|Component|Dynamic|Deployment)(?:\s|$)|sankey-beta(?:\s|$)|xychart-beta(?:\s|$)|block-beta(?:\s|$)|packet-beta(?:\s|$)|kanban(?:\s|$)|architecture-beta(?:\s|$)|zenuml(?:\s|$)|radar-beta(?:\s|$)|treemap-beta(?:\s|$))/;
  const DIAGRAM_LABELS = {
    sequenceDiagram: 'Sequence diagram', flowchart: 'Flowchart', graph: 'Graph',
    classDiagram: 'Class diagram', stateDiagram: 'State diagram', erDiagram: 'ER diagram',
    gantt: 'Gantt chart', pie: 'Pie chart', gitGraph: 'Git graph', journey: 'User journey',
    mindmap: 'Mindmap', timeline: 'Timeline', quadrantChart: 'Quadrant chart',
    requirementDiagram: 'Requirement diagram',
  };
  const MAX_DIAGRAM_CACHE = 64;
  const diagramCache = new Map();
  let diagramSeq = 0;
  let diagramThemeKey = '';
  let diagramModal = null;

  function mermaidHeader(code) {
    const ls = code.replace(/\r\n?/g, '\n').split('\n');
    let j = 0;
    while (j < ls.length && !ls[j].trim()) j++;
    if (ls[j]?.trim() === '---') {
      for (j++; j < ls.length && ls[j].trim() !== '---'; j++);
      j++;
    }
    while (j < ls.length && (!ls[j].trim() || ls[j].trim().startsWith('%%'))) j++;
    return (ls[j] || '').trim();
  }
  const isMermaidSource = (code) => MERMAID_HEADER.test(mermaidHeader(code));
  const isDiagramBlock = (lang, code) => /^(?:mermaid|mmd|diagram)$/i.test(lang) || (!lang && isMermaidSource(code));
  function diagramLabel(code) {
    const head = mermaidHeader(code).split(/\s/)[0].replace(/-v2$/, '');
    return DIAGRAM_LABELS[head] || 'Diagram';
  }
  function sanitizeMermaid(src) {
    return src.replace(/(\b[\w-]+)\[(?![(["/\\])([^\]\n"]*[()][^\]\n"]*)\]/g, (_, nodeId, label) => `${nodeId}["${label.replace(/"/g, '#quot;')}"]`);
  }
  function matchInlineDiagram(lines, start) {
    const line = lines[start];
    const open = line.indexOf('`');
    if (open >= 0 && !line.slice(open).startsWith('```')) {
      const rest = line.slice(open + 1);
      if (!rest.includes('`') && MERMAID_HEADER.test(rest.trim())) {
        const body = [rest];
        let closed = false;
        let end = start;
        let after = '';
        for (let k = start + 1; k < lines.length; k++) {
          const idx = lines[k].indexOf('`');
          if (idx >= 0) {
            if (idx > 0) body.push(lines[k].slice(0, idx));
            after = lines[k].slice(idx + 1).trim();
            closed = true;
            end = k;
            break;
          }
          body.push(lines[k]);
          end = k;
        }
        if (closed || body.length >= 2) return { before: line.slice(0, open).trim(), code: body.join('\n'), after, closed, end };
      }
    }
    if (MERMAID_HEADER.test(line.trim())) {
      const body = [line];
      let end = start;
      for (let k = start + 1; k < lines.length; k++) {
        if (!lines[k].trim() || /^(`{3,}|~{3,})/.test(lines[k])) break;
        body.push(lines[k]);
        end = k;
      }
      if (body.length >= 2) return { before: '', code: body.join('\n'), after: '', closed: true, end };
    }
    return null;
  }
  function currentThemeKey() {
    const b = document.body;
    return b.classList.contains('vscode-light') || b.classList.contains('vscode-high-contrast-light') ? 'light' : 'dark';
  }
  function initMermaid(force = false) {
    const m = window.mermaid;
    if (!m) return false;
    const key = currentThemeKey();
    if (!force && diagramThemeKey === key) return true;
    diagramThemeKey = key;
    const cs = getComputedStyle(document.body);
    const css = (v, fallback) => cs.getPropertyValue(v).trim() || fallback;
    const dark = key === 'dark';
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 1;
    const ctx2d = canvas.getContext('2d', { willReadFrequently: true });
    const color = (v, fallback) => {
      const raw = cs.getPropertyValue(v).trim();
      const val = raw && typeof CSS !== 'undefined' && CSS.supports('color', raw) ? raw : fallback;
      if (!ctx2d) return fallback;
      ctx2d.clearRect(0, 0, 1, 1);
      ctx2d.fillStyle = dark ? '#1e1e1e' : '#ffffff';
      ctx2d.fillRect(0, 0, 1, 1);
      ctx2d.fillStyle = val;
      ctx2d.fillRect(0, 0, 1, 1);
      const [r, g, b] = ctx2d.getImageData(0, 0, 1, 1).data;
      return `#${((1 << 24) | (r << 16) | (g << 8) | b).toString(16).slice(1)}`;
    };
    const bg = color('--bg', dark ? '#1e1e1e' : '#ffffff');
    const surface = color('--surface-high', dark ? '#2a2a2a' : '#f3f3f3');
    const fg = color('--on-surface', dark ? '#e5e5e5' : '#1f1f1f');
    const muted = color('--on-surface-variant', dark ? '#a3a3a3' : '#616161');
    const border = color('--border', dark ? '#454545' : '#d4d4d4');
    const accent = color('--accent', dark ? '#9fcaff' : '#0061a4');
    const font = css('--vscode-font-family', 'system-ui, sans-serif');
    m.initialize({
      startOnLoad: false,
      securityLevel: 'strict',
      suppressErrorRendering: true,
      theme: 'base',
      fontFamily: font,
      themeVariables: {
        darkMode: dark,
        background: bg,
        primaryColor: surface,
        primaryTextColor: fg,
        primaryBorderColor: border,
        secondaryColor: color('--surface', surface),
        secondaryTextColor: fg,
        secondaryBorderColor: border,
        tertiaryColor: color('--surface-highest', surface),
        tertiaryTextColor: fg,
        tertiaryBorderColor: border,
        lineColor: muted,
        textColor: fg,
        mainBkg: surface,
        nodeBorder: border,
        clusterBkg: color('--surface', surface),
        clusterBorder: border,
        titleColor: fg,
        edgeLabelBackground: bg,
        actorBkg: surface,
        actorBorder: accent,
        actorTextColor: fg,
        actorLineColor: muted,
        signalColor: fg,
        signalTextColor: fg,
        labelBoxBkgColor: surface,
        labelBoxBorderColor: border,
        labelTextColor: fg,
        loopTextColor: fg,
        noteBkgColor: color('--accent-container', surface),
        noteTextColor: color('--on-accent-container', fg),
        noteBorderColor: accent,
        activationBkgColor: color('--surface-highest', surface),
        activationBorderColor: accent,
        sequenceNumberColor: bg,
      },
      sequence: { useMaxWidth: false, showSequenceNumbers: false, wrap: true },
      flowchart: { useMaxWidth: true, htmlLabels: true },
    });
    return true;
  }
  function parseSafeSvg(svgText) {
    const doc = new DOMParser().parseFromString(svgText, 'text/html');
    const svg = doc.body.querySelector('svg');
    if (!svg) return null;
    svg.querySelectorAll('script, iframe, object, embed').forEach((n) => n.remove());
    for (const n of svg.querySelectorAll('*')) {
      for (const a of [...n.attributes]) {
        if (/^on/i.test(a.name) || (/^(?:href|xlink:href)$/i.test(a.name) && /^\s*javascript:/i.test(a.value))) n.removeAttribute(a.name);
      }
    }
    return document.importNode(svg, true);
  }
  function openDiagramModal(title, svgText) {
    diagramModal?.remove();
    const dlg = el('dialog', 'diagram-modal');
    dlg.setAttribute('aria-label', title);
    let scale = 1;
    const zoomLabel = el('span', 'diagram-zoom-val', '100%');
    const stage = el('div', 'diagram-modal-stage');
    const inner = el('div', 'diagram-modal-inner');
    const svg = parseSafeSvg(svgText);
    if (svg) inner.append(svg);
    stage.append(inner);
    const applyZoom = (next) => {
      scale = Math.max(0.25, Math.min(4, next));
      zoomLabel.textContent = `${Math.round(scale * 100)}%`;
      inner.style.transform = `scale(${scale})`;
    };
    const head = el('div', 'diagram-modal-head');
    head.append(
      icon('type-hierarchy'),
      el('span', 'diagram-title', title),
      el('span', 'spacer'),
      button('action', icon('zoom-out'), () => applyZoom(scale - 0.2), 'Zoom out'),
      zoomLabel,
      button('action', icon('zoom-in'), () => applyZoom(scale + 0.2), 'Zoom in'),
      button('action', icon('screen-normal'), () => applyZoom(1), 'Reset zoom'),
      button('action', icon('close'), () => dlg.close(), 'Close'),
    );
    dlg.append(head, stage);
    dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
    dlg.addEventListener('close', () => { dlg.remove(); if (diagramModal === dlg) diagramModal = null; });
    stage.addEventListener('wheel', (e) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      e.preventDefault();
      applyZoom(scale + (e.deltaY < 0 ? 0.15 : -0.15));
    }, { passive: false });
    document.body.append(dlg);
    diagramModal = dlg;
    dlg.showModal();
  }
  function cacheDiagram(key, val) {
    if (diagramCache.size >= MAX_DIAGRAM_CACHE) diagramCache.delete(diagramCache.keys().next().value);
    diagramCache.set(key, val);
  }
  function diagramCard(code, closed = true) {
    const trimmed = code.trim();
    const title = diagramLabel(trimmed);
    const wrap = el('div', 'diagram');
    wrap.dataset.code = trimmed;
    const head = el('div', 'diagram-head');
    const left = el('span', 'diagram-label');
    left.append(icon('type-hierarchy'), el('span', null, title));
    const body = el('div', 'diagram-body');
    const pre = el('pre', 'diagram-code');
    pre.append(highlight(code, 'mermaid'));
    pre.hidden = true;
    let showingCode = false;
    let renderedSvg = '';
    const toggleBtn = button('action', icon('code'), () => {
      showingCode = !showingCode;
      body.hidden = showingCode;
      pre.hidden = !showingCode;
      toggleBtn.replaceChildren(icon(showingCode ? 'preview' : 'code'));
      toggleBtn.title = showingCode ? 'Show diagram' : 'Show source';
      toggleBtn.setAttribute('aria-label', toggleBtn.title);
    }, 'Show source');
    const expandBtn = button('action', icon('screen-full'), () => {
      if (renderedSvg) openDiagramModal(title, renderedSvg);
    }, 'Expand diagram');
    expandBtn.hidden = true;
    const editBtn = button('action', icon('edit'), () => vscode.postMessage({ type: 'editDiagram', code }), 'Edit in Flow Editor');
    const copy = button('action', icon('copy'), () => navigator.clipboard.writeText(code).then(() => {
      copy.replaceChildren(icon('check')); setTimeout(() => copy.replaceChildren(icon('copy')), 1200);
    }), 'Copy source');
    const acts = el('span', 'diagram-acts');
    acts.append(editBtn, expandBtn, toggleBtn, copy);
    head.append(left, acts);
    wrap.append(head, body, pre);

    if (!closed || !window.mermaid) {
      body.hidden = true;
      pre.hidden = false;
      showingCode = true;
      toggleBtn.hidden = true;
      return wrap;
    }

    const mountSvg = (svgText) => {
      const svg = parseSafeSvg(svgText);
      if (!svg) return false;
      renderedSvg = svgText;
      body.classList.remove('loading', 'failed');
      body.replaceChildren(svg);
      expandBtn.hidden = false;
      return true;
    };
    const showError = (msg) => {
      body.classList.remove('loading');
      body.classList.add('failed');
      const err = el('div', 'diagram-error');
      err.append(icon('warning'), el('span', null, msg || 'Could not render diagram'));
      body.replaceChildren(err);
      pre.hidden = false;
      toggleBtn.hidden = true;
    };

    const key = `${currentThemeKey()}\0${trimmed}`;
    const cached = diagramCache.get(key);
    if (cached?.svg) {
      mountSvg(cached.svg);
      return wrap;
    }
    if (cached?.error) {
      showError(cached.error);
      return wrap;
    }

    body.classList.add('loading');
    body.append(el('span', 'diagram-status', 'Rendering diagram…'));
    initMermaid();
    const id = `mmd-${++diagramSeq}`;
    const renderDiagram = () =>
      window.mermaid.render(id, trimmed).catch((err) => {
        document.getElementById(`d${id}`)?.remove();
        const fixed = sanitizeMermaid(trimmed);
        if (fixed === trimmed) throw err;
        return window.mermaid.render(`${id}-s`, fixed);
      });
    Promise.resolve()
      .then(renderDiagram)
      .then(({ svg }) => {
        cacheDiagram(key, { svg });
        if (!wrap.isConnected) return;
        if (!mountSvg(svg)) showError('Empty SVG output');
      })
      .catch((e) => {
        document.getElementById(`d${id}`)?.remove();
        document.getElementById(`d${id}-s`)?.remove();
        const msg = e instanceof Error ? e.message.split('\n')[0] : String(e);
        cacheDiagram(key, { error: msg });
        if (wrap.isConnected) showError(msg);
      });
    return wrap;
  }
  new MutationObserver(() => {
    const next = currentThemeKey();
    if (!diagramThemeKey || next === diagramThemeKey) return;
    diagramCache.clear();
    initMermaid(true);
    log.querySelectorAll('.diagram').forEach((card) => {
      const code = card.dataset.code;
      if (code) card.replaceWith(diagramCard(code, true));
    });
  }).observe(document.body, { attributes: true, attributeFilter: ['class'] });

  // Syntax highlighting with highlight.js (common languages). Cached by (lang, code) so streaming
  // re-renders and tab switches never re-run highlight.js on unchanged code blocks.
  const MAX_HIGHLIGHT = 20_000;
  const MAX_HL_CACHE = 250;
  const hlCache = new Map();
  const LANG_ALIAS = { sh: 'bash', zsh: 'bash', shell: 'bash', console: 'bash', ts: 'typescript', js: 'javascript', py: 'python', rs: 'rust', yml: 'yaml', md: 'markdown', jsonc: 'json', tsx: 'typescript', jsx: 'javascript' };
  function highlight(code, lang, skipAuto = false) {
    const c = el('code', null, code);
    const hl = window.hljs;
    if (!hl || code.length > MAX_HIGHLIGHT) return c;
    const name = LANG_ALIAS[lang?.toLowerCase()] || lang?.toLowerCase() || '';
    const key = `${name}\0${code}`;
    const hit = hlCache.get(key);
    if (hit !== undefined) {
      if (hit) { c.innerHTML = hit; c.classList.add('hljs'); }
      return c;
    }
    try {
      const hasLang = Boolean(name && hl.getLanguage(name));
      const res = hasLang ? hl.highlight(code, { language: name, ignoreIllegals: true }) : (!skipAuto && code.length < 4_000 && code.includes('\n')) ? hl.highlightAuto(code) : null;
      const html = res && res.relevance !== 0 ? res.value : '';
      if (!skipAuto || hasLang) {
        if (hlCache.size >= MAX_HL_CACHE) hlCache.delete(hlCache.keys().next().value);
        hlCache.set(key, html);
      }
      if (html) {
        c.innerHTML = html;
        c.classList.add('hljs');
      }
    } catch { /* plain text */ }
    return c;
  }

  // Review findings go to the Problems panel; the chat shows a count instead of the JSON.
  function findingsChip(code) {
    let n = null;
    try { const d = JSON.parse(code); if (Array.isArray(d)) n = d.length; } catch { /* still streaming */ }
    const chip = el('div', 'findings');
    chip.append(icon(n ? 'warning' : 'pass'), el('span', null, n == null ? 'Collecting findings…' : n ? `${n} finding${n > 1 ? 's' : ''} in the Problems panel` : 'No findings'));
    if (n) chip.append(button('link', 'Show', () => vscode.postMessage({ type: 'showProblems' })));
    return chip;
  }
  // Replies with text not drawn yet, coalesced at ~32ms during rapid streaming to keep frames smooth.
  const dirty = new Set();
  let lastRenderMs = 0;
  let renderTimer = 0;
  function flushRender() {
    renderQueued = false;
    renderTimer = 0;
    lastRenderMs = performance.now();
    for (const r of dirty) if (r.body.isConnected) renderMarkdown(r.body, r.text, r === current);
    dirty.clear();
    scroll();
  }
  function scheduleRender() {
    if (current) dirty.add(current);
    if (renderQueued || renderTimer) return;
    const wait = 32 - (performance.now() - lastRenderMs);
    if (wait <= 0) {
      renderQueued = true;
      requestAnimationFrame(flushRender);
    } else {
      renderTimer = setTimeout(() => {
        renderTimer = 0;
        renderQueued = true;
        requestAnimationFrame(flushRender);
      }, wait);
    }
  }

  // ---------- Transcript ----------
  // Empty chat: modern minimal start workspace with brand mark, quick starter actions, and trigger hints.
  const WELCOME_ACTIONS = [
    {
      ic: 'compass',
      title: 'Explain codebase',
      desc: 'Map structure and entry points',
      prompt: 'Explain the architecture and key entry points of this workspace. Do not edit files.',
      submit: true,
    },
    {
      ic: 'git-compare',
      title: 'Review changes',
      desc: 'Check git diff for issues',
      prompt: 'Review my uncommitted git diff for bugs, edge cases, and regressions. Do not edit files.',
      submit: true,
    },
    {
      ic: 'bug',
      title: 'Debug an issue',
      desc: 'Trace root cause and fix it',
      prompt: 'Help me debug ',
      submit: false,
    },
    {
      ic: 'beaker',
      title: 'Write tests',
      desc: 'Add coverage for edge cases',
      prompt: 'Write focused unit tests for ',
      submit: false,
    },
  ];
  const WELCOME_HINTS = [
    { key: '@', label: 'Files & agents' },
    { key: '/', label: 'Skills & commands' },
    { key: '#', label: 'Context' },
  ];
  function updateWelcome() {
    const title = log.querySelector('.welcome-title');
    if (!title) return;
    title.textContent = state.workspaceName || 'New chat';
    title.title = title.textContent;
    const ix = state.index;
    const status = log.querySelector('.welcome-sub');
    status.classList.toggle('failed', ix?.state === 'failed');
    status.textContent = ix?.state === 'ready' ? `${ix.files.toLocaleString()} files indexed · ${ix.symbols.toLocaleString()} symbols`
      : ix?.state === 'indexing' ? (ix.phase === 'graph' ? 'Building dependency graph…' : `Indexing ${ix.files} files…`)
      : ix?.state === 'failed' ? 'Index unavailable' : 'Start with a question or a task';
    const graph = log.querySelector('.welcome-graph');
    graph.hidden = ix?.state !== 'ready' && ix?.state !== 'failed';
    graph.title = ix?.state === 'failed' ? ix.error : 'Open dependency graph';
    graph.setAttribute('aria-label', ix?.state === 'failed' ? 'Rebuild index' : graph.title);
    graph.replaceChildren(icon(ix?.state === 'failed' ? 'refresh' : 'type-hierarchy'));
  }
  function runWelcomeAction(a) {
    if (input.value.trim() || attachments.length) {
      triggerWelcomeHint(a.prompt);
      return;
    }
    if (a.submit && !state.busy) {
      input.value = a.prompt;
      autosize();
      $('form').requestSubmit();
      return;
    }
    input.focus();
    input.value = a.prompt;
    input.setSelectionRange(a.prompt.length, a.prompt.length);
    autosize();
    renderSlash();
  }
  function triggerWelcomeHint(prefix) {
    const cur = input.value;
    const sep = cur && !/\s$/.test(cur) ? ' ' : '';
    const next = cur + sep + prefix;
    input.focus();
    input.value = next;
    input.setSelectionRange(next.length, next.length);
    autosize();
    renderSlash();
  }
  function welcome() {
    if (log.children.length) return;
    const w = el('section', 'welcome');
    w.setAttribute('aria-label', 'Start a new chat');
    const inner = el('div', 'welcome-inner');

    const hero = el('header', 'welcome-hero');
    const badge = el('div', 'welcome-badge');
    badge.append(brandLogoSvg('welcome-logo'));
    const head = el('div', 'welcome-head');
    head.append(el('h2', 'welcome-title'), el('p', 'welcome-sub'));
    const graph = button('action welcome-graph', [], () => vscode.postMessage({ type: state.index?.state === 'failed' ? 'reindex' : 'showGraph' }));
    hero.append(badge, head, graph);

    const grid = el('div', 'welcome-grid');
    grid.setAttribute('role', 'group');
    grid.setAttribute('aria-label', 'Quick actions');
    for (const a of WELCOME_ACTIONS) {
      const card = el('button', 'welcome-card');
      card.type = 'button';
      const icBox = el('span', 'welcome-card-ic');
      icBox.append(icon(a.ic));
      const body = el('span', 'welcome-card-body');
      body.append(el('span', 'welcome-card-title', a.title), el('span', 'welcome-card-desc', a.desc));
      card.append(icBox, body, icon('arrow-right', 'welcome-card-go'));
      card.addEventListener('click', () => runWelcomeAction(a));
      grid.append(card);
    }

    const hints = el('div', 'welcome-hints');
    for (const h of WELCOME_HINTS) {
      const chip = el('button', 'welcome-hint');
      chip.type = 'button';
      chip.title = `Insert ${h.key} to browse ${h.label.toLowerCase()}`;
      chip.append(el('kbd', null, h.key), el('span', null, h.label));
      chip.addEventListener('click', () => triggerWelcomeHint(h.key));
      hints.append(chip);
    }

    inner.append(hero, grid, hints);
    w.append(inner);
    log.append(w);
    updateWelcome();
  }
  function response() {
    if (!turn) {
      turn = { el: el('div', 'turn'), response: null, items: [] };
      (drawnTurns || visibleTurns).push(turn);
      sink.append(turn.el);
    }
    if (!turn.response) {
      turn.response = el('div', 'response');
      turn.el.append(turn.response);
    }
    return turn.response;
  }
  // Consecutive tool, file, and note rows share one timeline.
  function step(row) {
    const res = response();
    let tl = res.lastElementChild;
    if (!tl?.classList.contains('timeline')) { tl = el('div', 'timeline'); res.append(tl); }
    row.prepend(el('span', 'dot'));
    tl.append(enter(row));
  }
  // The dot of a running call is its Stop control: a stop button sits inside the dot, so the state
  // colour and the rail stay as they are. `toolDone` removes the button and leaves the dot behind.
  function stopDot(row) {
    const dot = row.querySelector(':scope > .dot');
    if (!dot) return;
    const id = row.dataset.id;
    const btn = button('tool-stop dot-stop', icon('debug-stop'), () => vscode.postMessage({ type: 'stopTool', id }), 'Stop this command. The agent goes on.');
    dot.append(btn);
  }

  // One edit as it happened: its own counts and diff, with Keep and Undo (Undo reverts only this edit).
  function editCard(it) {
    const card = el('div', 'edit' + (it.undone ? ' undone' : ''));
    const slash = it.path.lastIndexOf('/');
    const head = el('div', 'edit-head');
    const name = el('span', 'edit-name', it.path.slice(slash + 1));
    name.title = it.path;
    const stat = el('span', 'stat');
    stat.append(el('span', 'add', `+${it.added ?? 0}`), el('span', 'del', `-${it.removed ?? 0}`));
    const acts = el('span', 'edit-acts');
    const keep = button('action', icon('check'), () => vscode.postMessage({ type: 'keep', paths: [it.path] }), `Keep changes to ${it.path}`);
    const undo = button('action', icon('discard'), () => vscode.postMessage({ type: 'undo', operation: it.operation }), `Undo this edit to ${it.path}`);
    keep.disabled = undo.disabled = Boolean(it.undone) || it.operation == null;
    if (!it.kept) acts.append(keep, undo);
    head.append(icon(it.added && !it.removed ? 'diff-added' : it.removed && !it.added ? 'diff-removed' : 'diff-modified'), name);
    if (slash >= 0) head.append(el('span', 'edit-dir', it.path.slice(0, slash)));
    head.append(stat, el('span', 'spacer'), acts);
    card.append(head);
    const text = (it.diff || '').replace(/\n$/, '');
    if (!text) return card;
    const lines = text.split('\n');
    const body = el('details', 'edit-diff');
    body.open = lines.length <= 12;
    body.append(el('summary', null, it.undone ? 'Change (undone)' : 'Change'));
    const pre = el('pre', 'diff');
    for (const l of lines) {
      const kind = l.startsWith('+++ ') || l.startsWith('--- ') ? 'meta' : l.startsWith('@@') ? 'hunk' : l[0] === '+' ? 'add' : l[0] === '-' ? 'del' : 'ctx';
      pre.append(el('span', `dl ${kind}`, l));
    }
    body.append(pre);
    if (it.diffCut) body.append(el('div', 'edit-note', 'Change shortened. Open the file to see all of it.'));
    card.append(body);
    return card;
  }
  // Auto-commit off: one card per turn lists the files written, with line counts that update on each edit.
  let turnFiles = null; // { body, files: Map<path, { added, removed }> }
  function filesCard(it) {
    if (!turnFiles) {
      const card = el('div', 'files-card');
      const body = el('div', 'files-body');
      card.append(body);
      step(card);
      turnFiles = { body, files: new Map() };
    }
    const { body, files } = turnFiles;
    const f = files.get(it.path) ?? { added: 0, removed: 0, edits: 0, undone: 0, kept: 0 };
    f.added += it.added ?? 0;
    f.removed += it.removed ?? 0;
    f.edits++;
    if (it.undone) f.undone++;
    if (it.kept) f.kept++;
    files.set(it.path, f);
    const total = [...files.values()].reduce((s, v) => ({ added: s.added + v.added, removed: s.removed + v.removed }), { added: 0, removed: 0 });
    const head = el('div', 'files-head');
    const totalStat = el('span', 'stat');
    totalStat.append(el('span', 'add', `+${total.added}`), el('span', 'del', `-${total.removed}`));
    head.append(icon('files'), el('span', 'files-title', `${files.size} file${files.size === 1 ? '' : 's'} written`), el('span', 'spacer'), totalStat);
    // Many files: the count only (the Changes panel keeps Keep all and Undo all).
    if (files.size > MAX_LISTED_FILES) {
      body.replaceChildren(head, el('div', 'files-many', 'Too many files to list. Keep all or Undo all in the Changes panel, or review them in Source Control.'));
      return void scroll();
    }
    const list = el('ul', 'files-list');
    for (const [path, v] of files) {
      const slash = path.lastIndexOf('/');
      const name = [el('span', 'edit-name', path.slice(slash + 1))];
      if (slash >= 0) name.push(el('span', 'edit-dir', path.slice(0, slash)));
      const open = button('file-btn', name, () => vscode.postMessage({ type: 'diffFile', path }), `Show changes in ${path}`);
      const stat = el('span', 'stat');
      stat.append(el('span', 'add', `+${v.added}`), el('span', 'del', `-${v.removed}`));
      // Each file has its own Undo: it reverts the agent's changes to this file only.
      const undone = v.undone === v.edits, kept = v.kept + v.undone === v.edits && v.kept > 0;
      const row = el('li', undone ? 'undone' : kept ? 'kept' : '');
      row.append(open, stat);
      if (undone || kept) row.append(el('span', 'file-state', undone ? 'Undone' : 'Kept'));
      else row.append(button('action file-undo', icon('discard'), (e) => { e.currentTarget.disabled = true; vscode.postMessage({ type: 'revert', paths: [path] }); }, `Undo the changes to ${path} only`));
      list.append(row);
    }
    body.replaceChildren(head, list);
    scroll();
  }
  function renderItem(it) {
    log.querySelector('.welcome')?.remove();
    switch (it.kind) {
      case 'user': {
        turn = { el: el('div', 'turn'), response: null, items: [it] };
        (drawnTurns || visibleTurns).push(turn);
        turnFiles = null;
        const req = enter(el('div', 'request'));
        // Your message keeps its line breaks and shows `code`, ``` blocks, and tables like a reply.
        const body = el('div', 'request-text md');
        renderMarkdown(body, it.text);
        const actions = el('div', 'request-actions');
        actions.append(
          button('action copy-msg', icon('copy'), () => copyText(it.text), 'Copy message'),
          button('action delete-msg', icon('trash'), () => {
            const promptIndex = older.filter((x) => x.kind === 'user').length + [...log.querySelectorAll('.request')].indexOf(req);
            vscode.postMessage({ type: 'deletePrompt', id: it.id, promptIndex });
          }, 'Delete prompt from chat and context'),
        );
        // #11: put the files back as they were before this request (and the ones after it).
        if (it.id) {
          req.dataset.id = it.id;
          const restore = button('action restore-msg', icon('discard'), () => vscode.postMessage({ type: 'restoreTo', id: it.id }), 'Restore to here: undo the edits of this request and every later one');
          restore.hidden = !it.operations?.length;
          actions.append(restore);
        }
        req.append(body, actions);
        if (it.images) {
          const n = el('div', 'request-images');
          n.append(icon('file-media'), document.createTextNode(`${it.images} image${it.images > 1 ? 's' : ''} attached`));
          req.append(n);
        }
        // The files that went with the message: the open file (or its selection) and @ mentions.
        if (it.context?.length) {
          const n = el('div', 'request-ctx');
          n.setAttribute('aria-label', 'Sent with the message');
          for (const c of it.context) {
            const name = c.path.replace(/\/$/, '').split('/').pop() + (c.path.endsWith('/') ? '/' : '');
            const chip = button('ctx-chip sent', [icon(c.lines ? 'selection' : c.path.endsWith('/') ? 'folder' : 'file'), el('span', 'ctx-name', name), ...(c.lines ? [el('span', 'ctx-lines', c.lines)] : [])], () => vscode.postMessage({ type: 'openFile', path: c.path.replace(/\/$/, '') }), `${c.path}${c.lines ? ` ${c.lines}` : ''}: sent with this message`);
            n.append(chip);
          }
          req.append(n);
        }
        turn.el.append(req);
        sink.append(turn.el);
        current = null;
        break;
      }
      case 'assistant': {
        const body = el('div', 'md');
        const msg = enter(el('div', 'message'));
        msg.append(body, button('action copy-msg', icon('copy'), () => copyText(current?.body === body ? current.text : body.innerText), 'Copy response'));
        response().append(msg);
        renderMarkdown(body, it.text);
        current = { body, text: it.text, item: it };
        break;
      }
      case 'tool': {
        const row = el('div', 'row tool');
        row.dataset.id = it.id;
        const st = it.ok === undefined ? 'run' : it.ok ? 'ok' : 'fail';
        row.dataset.state = st;
        const [owner, full] = it.tool.includes(' › ') ? it.tool.split(' › ') : [null, it.tool];
        // The task-x tools that Claude Code calls over MCP show like the built-in ones.
        const tool = full.replace(/^mcp__task-x__/, '');
        const plain = TOOL_LABELS[tool] || tool.replace(/^mcp__([^_]+)__/, '$1: ');
        if (tool === 'browser') row.classList.add('browser');
        const label = ({ outdated: 'Outdated · ', timedOut: 'Timed out · ', cancelled: 'Stopped · ' }[it.jobState] || '') + (owner ? owner + ' › ' : '') + toolStateLabel(tool, plain, st);
        // A running or failed edit shows as a row; once it succeeds, its edit card replaces the row.
        if (EDIT_TOOLS.has(tool)) { row.dataset.edit = '1'; if (it.ok === true) row.classList.add('quiet'); }
        const lab = el('span', 'label', label);
        lab.dataset.tool = it.tool;
        if (tool === 'browser') row.append(icon('globe', 'browser-icon'));
        row.append(lab);
        if (it.browser) row.append(browserChip(it.browser));
        row.append(el('span', EXPANDED.has(tool) ? 'detail cmd' : 'detail', it.detail || ''));
        if (/^(?:run_command|run_shell_command|Bash|run_tests|check_build|run_linter|format_code)$/.test(tool)) {
          row.append(button('action tool-term', icon('terminal'), () => vscode.postMessage({ type: 'openTerminal', command: it.detail || '' }), 'Open in Terminal'));
        }
        step(row);
        // The dot itself is the stop control while the call runs; `toolDone` clears it.
        if (it.stop && it.ok === undefined && state.busy) stopDot(row);
        attachOutput(row, it.id, it.tool, it.ok !== false, it.output, it.outputCut, it.ok === undefined && state.busy);
        tokenChip(row, it.tokens);
        if (it.svg && it.ok) svgPreview(row, it.id, it.svg);
        else if (it.image && it.ok) {
          const term = row.nextElementSibling?.classList.contains('term') ? row.nextElementSibling : null;
          (term || row).after(imageCard(it.image));
        }
        current = null;
        break;
      }
      case 'file':
        if (state.autoCommit || state.night) step(editCard(it));
        else filesCard(it);
        current = null;
        break;
      case 'compressed': {
        // How much context compression saved, and how.
        const row = el('div', 'task-info');
        const chip = el('span', 'tchip squeeze');
        const how = [it.pruned ? `${it.pruned} old tool result${it.pruned > 1 ? 's' : ''} shortened` : '', it.folded ? `${it.folded} earlier messages summarized` : '', it.dropped ? 'repository excerpts removed' : ''].filter(Boolean).join(', ');
        chip.title = `${how}. The window is ${fmtCount(it.window)} tokens.`;
        chip.append(icon('fold'), el('span', null, it.before ? `Context compressed: ${fmtCount(it.before)} → ${fmtCount(it.after)} tokens` : 'Context compressed'));
        row.append(chip);
        if (how) row.append(el('span', 'tnote', how));
        step(row);
        current = null;
        break;
      }
      case 'taskInfo': {
        response().append(enter(taskInfo(it)));
        current = null;
        break;
      }
      case 'steer': {
        // A message the agent read during the run, shown where it joined.
        const row = enter(el('div', 'steer'));
        row.append(icon('arrow-right'), el('span', 'steer-text', it.text));
        response().append(row);
        current = null;
        break;
      }
      case 'context': {
        const row = el('div', 'row note');
        row.append(el('span', null, it.text));
        step(row);
        break;
      }
      case 'summary': {
        const s = enter(el('div', 'summary ' + (it.ok ? 'ok' : it.signIn ? 'auth' : 'warn')));
        const head = el('div', 'summary-head');
        head.append(icon(it.ok ? 'pass-filled' : it.signIn ? 'account' : 'warning'), el('span', 'summary-title', it.title ?? it.text));
        s.append(head);
        if (it.title === undefined) { response().append(s); current = null; break; }
        if (it.error) s.append(el('div', 'summary-error', it.error));
        if (it.stats?.length) {
          const chips = el('div', 'chips');
          for (const t of it.stats) chips.append(el('span', 'chip', t));
          s.append(chips);
        }
        const acts = el('div', 'summary-actions');
        if (it.signIn) acts.append(button('btn small', [icon('sign-in'), 'Sign in with Anthropic'], () => vscode.postMessage({ type: 'signIn' })));
        if (it.raiseLimit) acts.append(button('btn small secondary', [icon('settings-gear'), 'Raise limit'], () => vscode.postMessage({ type: 'openSettings', query: 'task-x.agent.maxIterations' }), 'Change the turn limit'));
        if (it.canContinue) {
          acts.append(button('btn small secondary', [icon('debug-continue'), 'Continue'], () => {
            if (it.status === 'interrupted') vscode.postMessage({ type: 'resume' });
            else vscode.postMessage({ type: 'send', text: 'Continue the task from where you stopped. Check what is already done, finish the remaining work, then run the build and tests.' });
          }, 'Continue this task'));
        }
        if (acts.childElementCount) s.append(acts);
        response().append(s);
        current = null;
        break;
      }
      case 'lane': {
        // An earlier turn drawn late shows its subtask as it is now, and leaves the board alone.
        response().append(enter(laneCard(drawingOlder ? lanes.get(it.taskId) ?? it : it)));
        current = null;
        if (!drawingOlder) {
          lanes.set(it.taskId, it);
          renderBoard();
        }
        break;
      }
      case 'questions': {
        response().append(questionCard(it.questions, it.answers, null, it.other));
        current = null;
        break;
      }
      case 'error': {
        const e = enter(el('div', 'error'));
        e.setAttribute('role', 'alert');
        e.append(icon('error'), el('span', null, it.text));
        if (it.retryText) e.append(button('link', 'Retry', () => { e.remove(); vscode.postMessage({ type: 'send', text: it.retryText }); }));
        response().append(e);
        current = null;
        break;
      }
    }
    if (it.kind !== 'user' && turn) turn.items.push(it);
  }
  // What the agent works with: the task kind, the context files it was given, instructions, skills.
  const KIND_ICONS = { question: 'question', bugInvestigation: 'bug', codeModification: 'code', newFeature: 'sparkle', refactoring: 'wand', testing: 'beaker', documentation: 'book', repositoryWide: 'repo', architecture: 'type-hierarchy' };
  function taskInfo(it) {
    const row = el('div', 'task-info');
    row.setAttribute('aria-label', 'Task context');
    const kind = el('span', 'tchip kind');
    kind.append(icon(KIND_ICONS[it.taskKind] || 'circle-filled'), el('span', null, it.label));
    row.append(kind);
    const sources = it.sources?.length ? it.sources : (it.files || []).map((path) => ({ path }));
    if (sources.length) {
      const details = el('details', 'context-sources');
      const summary = el('summary', 'source-toggle');
      const count = new Set(sources.map((s) => s.path)).size;
      summary.append(icon('chevron-right'), icon('library'), el('span', '', `${count} indexed file${count === 1 ? '' : 's'}`));
      if (it.excerptTokens) summary.append(el('span', 'source-tokens', `~${it.excerptTokens.toLocaleString()} tokens`));
      details.append(summary);
      for (const s of sources) {
        const range = s.startLine ? `#L${s.startLine}-L${s.endLine}` : '';
        const link = button('source-link', [
          el('span', 'source-path', s.path),
          el('span', 'source-lines', range.slice(1)),
        ], () => vscode.postMessage({ type: 'openFile', path: s.path.split('/').map(encodeURIComponent).join('/') + range }), s.path + range);
        if (s.reason) link.append(el('span', 'source-reason', s.reason));
        details.append(link);
      }
      row.append(details);
    }
    for (const ins of it.instructions || []) {
      const c = el('span', 'tchip instr');
      c.title = `Instructions: ${ins.path}`;
      c.append(icon('book'), el('span', 'tname', ins.label));
      row.append(c);
    }
    for (const sk of it.skills || []) {
      const c = el('span', 'tchip skill');
      c.title = `Skill: ${sk}`;
      c.append(icon('zap'), el('span', 'tname', sk));
      row.append(c);
    }
    return row;
  }

  // A subagent lane: role, model, live tool steps, result, and Stop / Apply / Discard / Open.
  const LANE_STATUS = { running: 'Running', completed: 'Done', cancelled: 'Stopped', failed: 'Failed', maxIterations: 'Turn limit', stuck: 'Stuck', providerError: 'Model error', deadlineExceeded: 'Time limit', budgetExceeded: 'Budget' };
  // `seen` is the number of steps already on screen; later steps animate in.
  function laneCard(it, seen) {
    const card = el('section', 'lane');
    card.dataset.taskId = it.taskId;
    card.dataset.hidden = String(it.hidden || 0);
    card.dataset.role = it.role;
    card.dataset.state = it.status === 'running' ? 'run' : it.status === 'completed' ? 'ok' : 'fail';
    card.setAttribute('aria-label', `Subagent ${it.name}`);
    const head = el('div', 'lane-head');
    const role = el('span', 'lane-role');
    role.append(icon(it.agent ? 'task-x' : ROLE_ICONS[it.role] || 'person'), el('span', null, [it.step, it.agent || it.role].filter(Boolean).join(' · ')));
    head.append(role, el('span', 'lane-model', it.model), el('span', 'spacer'), el('span', 'lane-status', LANE_STATUS[it.status] || it.status));
    const open = () => vscode.postMessage({ type: 'openSubagent', taskId: it.taskId });
    head.append(button('action', icon('open-preview'), open, 'Open this subagent’s activity in a tab'));
    if (it.status === 'running' && it.stoppable !== false) head.append(button('action stop-btn', icon('debug-stop'), () => vscode.postMessage({ type: 'stopLane', taskId: it.taskId }), 'Stop this subagent'));
    const goal = el('div', 'lane-goal', it.objective);
    goal.title = 'Open this subagent’s activity in a tab';
    goal.addEventListener('click', open);
    card.append(head, goal);
    // While it runs, one live line says what it does now; the full step list stays folded.
    if (it.status === 'running') {
      const now = el('div', 'lane-now');
      now.append(icon('loading', 'codicon-modifier-spin'), el('span', null, laneNow(it)));
      card.append(now);
    }
    const body = el('details', 'lane-body');
    body.open = false;
    const steps = el('summary', null, `${(it.hidden || 0) + it.steps.length} step${(it.hidden || 0) + it.steps.length === 1 ? '' : 's'}`);
    body.append(steps);
    if (it.hidden) body.append(el('div', 'lane-step muted', `${it.hidden} earlier steps`));
    for (const st of it.steps) {
      const row = el('div', 'lane-step');
      if (seen !== undefined && body.querySelectorAll('.lane-step:not(.muted)').length >= seen) row.classList.add('enter');
      row.dataset.state = st.ok === undefined ? 'run' : st.ok ? 'ok' : 'fail';
      row.append(el('span', 'dot'), el('span', 'label', TOOL_LABELS[st.tool] || st.tool), el('span', EXPANDED.has(st.tool) ? 'detail cmd' : 'detail', st.detail || ''));
      body.append(row);
    }
    if (it.steps.length || it.hidden) card.append(body);
    if (it.error) card.append(el('div', 'lane-error', it.error));
    const foot = el('div', 'lane-foot');
    const chips = el('div', 'chips');
    if (it.files) { const c = el('span', 'chip stat'); c.append(`${it.files} file${it.files > 1 ? 's' : ''} `, el('span', 'add', `+${it.added || 0}`), ' ', el('span', 'del', `-${it.removed || 0}`)); chips.append(c); }
    if (it.cost) chips.append(el('span', 'chip', it.cost));
    else if (it.tokens) chips.append(el('span', 'chip', `${it.tokens} tokens`));
    if (it.merge) chips.append(el('span', 'chip merge-' + it.merge, { merged: 'Merged', conflict: 'Merge conflict', discarded: 'Discarded' }[it.merge]));
    foot.append(chips, el('span', 'spacer'));
    const pending = it.worktree && it.files && it.status !== 'running' && (!it.merge || it.merge === 'conflict');
    if (pending) {
      foot.append(
        button('btn small', [icon('check'), 'Apply'], () => vscode.postMessage({ type: 'applyWorktree', name: it.worktree }), 'Apply this worktree to the working tree'),
        button('btn small secondary', 'Discard', () => vscode.postMessage({ type: 'discardWorktree', name: it.worktree }), 'Delete this worktree'),
      );
    }
    if (it.dir && it.status !== 'running' && it.merge !== 'merged' && it.merge !== 'discarded') foot.append(button('action', icon('folder-opened'), () => vscode.postMessage({ type: 'openWorktree', name: it.name }), 'Open the worktree in a new window'));
    if (chips.childElementCount || foot.childElementCount > 2) card.append(foot);
    if (it.mergeError) card.append(el('div', 'lane-error', it.mergeError));
    return card;
  }

  // Terminal-style output: scrollable (and resizable), with Copy and Open in Editor.
  const EXPANDED = new Set(['run_command', 'Bash']);
  function outputBlock(id, output, cut, expanded) {
    const box = el('div', 'term');
    box.dataset.id = id;
    box.hidden = !expanded;
    const head = el('div', 'term-head');
    head.append(icon('terminal'), el('span', null, 'Output'), el('span', 'spacer'));
    const expand = button('action term-expand', icon('unfold'), () => {
      const full = box.classList.toggle('full');
      expand.replaceChildren(icon(full ? 'fold' : 'unfold'));
      expand.title = full ? 'Show less' : 'Show more lines';
      expand.setAttribute('aria-expanded', String(full));
    }, 'Show more lines');
    expand.setAttribute('aria-expanded', 'false');
    head.append(
      expand,
      button('action', icon('copy'), () => vscode.postMessage({ type: 'copyOutput', id }), 'Copy output'),
      button('action', icon('go-to-file'), () => vscode.postMessage({ type: 'openOutput', id }), 'Open in editor'),
    );
    const body = el('pre', 'term-body', output);
    body.tabIndex = 0;
    body.setAttribute('aria-label', 'Command output');
    box.append(head, body);
    if (cut) box.append(el('div', 'term-note', 'Showing the start of the output. Open in editor to see all of it.'));
    fitTerm(box);
    return box;
  }
  // Offers Expand only when the output is longer than the ten lines on show. A hidden block is
  // measured when it opens.
  const TERM_LINES = 10;
  function fitTerm(box) {
    const body = box.querySelector('.term-body');
    if (body) box.classList.toggle('long', body.textContent.split('\n').length > TERM_LINES || body.scrollHeight > body.clientHeight + 1);
    requestAnimationFrame(() => {
      if (body && !box.hidden && body.clientHeight) box.classList.toggle('long', box.classList.contains('full') || body.scrollHeight > body.clientHeight + 1);
    });
  }
  // Where a browser call ran: VS Code's integrated browser, or Chrome, Edge, ... over a DevTools port.
  function browserChip(name) {
    const vs = name === 'VS Code';
    const chip = el('span', 'browser-where');
    chip.append(icon(vs ? 'vscode' : 'browser'), el('span', null, vs ? 'VS Code browser' : name));
    chip.title = vs ? "Ran in VS Code's integrated browser" : `Ran in ${name}, through its DevTools port`;
    return chip;
  }
  // About how many tokens a tool result adds to the conversation (it is sent again on every later turn).
  function tokenChip(row, tokens) {
    row.querySelector(':scope > .tok')?.remove();
    if (!tokens) return;
    const chip = el('span', `tok${tokens >= 4000 ? ' big' : ''}`, `${fmtCount(tokens)} tok`);
    chip.title = `This result adds about ${tokens.toLocaleString()} tokens to the conversation. Each later turn sends it again until the history is compressed.`;
    const after = row.querySelector(':scope > .detail');
    after ? after.after(chip) : row.append(chip);
  }
  // A rendered SVG under its render_svg row: the file as it is now, with Open and Export PNG. One per
  // file: a newer render of the same file replaces the older preview. The image comes from the
  // extension (`svgImage`) and is never saved with the chat.
  function svgPreview(row, id, path) {
    log.querySelectorAll('.svg-preview').forEach((p) => { if (p.dataset.path === path) p.remove(); });
    const box = el('div', 'svg-preview loading');
    box.dataset.id = id;
    box.dataset.path = path;
    const frame = el('div', 'svg-frame');
    const img = el('img');
    img.alt = `Preview of ${path}`;
    frame.append(img, el('span', 'svg-status', 'Rendering…'));
    const bar = el('div', 'svg-bar');
    const name = el('span', 'svg-name', path.split('/').pop());
    name.title = path;
    bar.append(
      icon('file-media'), name, el('span', 'spacer'),
      button('action', icon('color-mode'), () => box.classList.toggle('dark'), 'Switch between a light and a dark background'),
      button('btn small secondary', [icon('go-to-file'), 'Open'], () => vscode.postMessage({ type: 'openFile', path }), `Open ${path}`),
      button('btn small secondary', [icon('export'), 'Export PNG…'], () => vscode.postMessage({ type: 'exportSvg', path }), 'Save PNG files at the sizes you pick'),
    );
    box.append(frame, bar);
    const term = row.nextElementSibling?.classList.contains('term') ? row.nextElementSibling : null;
    (term || row).after(box);
    vscode.postMessage({ type: 'svgPreview', id, path });
  }

  // Shell commands always get a block: "Running…" until the result comes, then the output (or a note that it printed nothing).
  function attachOutput(row, id, tool, ok, output, cut, running = false) {
    const shell = EXPANDED.has(tool.split(' › ').pop());
    const text = output || (shell ? (running ? 'Running…' : '(no output)') : '');
    if (!text) return;
    const prev = row.nextElementSibling?.classList.contains('term') ? row.nextElementSibling : null;
    if (prev) {
      prev.querySelector('.term-body').textContent = text;
      prev.classList.toggle('running', running);
      if (cut && !prev.querySelector('.term-note')) prev.append(el('div', 'term-note', 'Showing the start of the output. Open in editor to see all of it.'));
      if (!ok) prev.hidden = false;
      fitTerm(prev);
      return;
    }
    const box = outputBlock(id, text, cut, shell || !ok);
    box.classList.toggle('running', running);
    const toggle = button('action', icon(box.hidden ? 'chevron-right' : 'chevron-down'), () => {
      box.hidden = !box.hidden;
      fitTerm(box);
      toggle.replaceChildren(icon(box.hidden ? 'chevron-right' : 'chevron-down'));
      toggle.setAttribute('aria-expanded', String(!box.hidden));
    }, 'Show output');
    toggle.setAttribute('aria-expanded', String(!box.hidden));
    row.append(el('span', 'spacer'), toggle);
    row.after(box);
  }

  // Questions from the agent. A live card (callId set) sends the answers; a saved one only shows them.
  function questionCard(questions, answers, callId, other) {
    return callId ? liveQuestionCard(questions, callId) : savedQuestionCard(questions, answers, other);
  }
  function questionHead(text, extra) {
    const head = el('div', 'q-head');
    head.append(icon('comment-discussion'), el('span', 'q-title', text));
    if (extra) head.append(el('span', 'spacer'), extra);
    return head;
  }
  function savedQuestionCard(questions, answers, other) {
    const card = el('div', 'questions resolved');
    card.append(questionHead(questions.length > 1 ? 'Questions' : 'Question', answers ? null : el('span', 'q-badge', 'Skipped')));
    const list = el('ol', 'q-summary');
    for (const q of questions) {
      const li = el('li');
      li.append(el('div', 'q-text', q.text));
      const vals = [...(answers?.[q.id] ?? [])];
      const typed = other?.[q.id];
      const row = el('div', 'q-picked');
      for (const v of vals) row.append(el('span', 'q-chip', v));
      if (typed) row.append(el('span', 'q-chip typed', typed));
      if (!vals.length && !typed) row.append(el('span', 'q-none', answers ? 'No answer' : '—'));
      li.append(row);
      list.append(li);
    }
    card.append(list);
    return card;
  }
  function liveQuestionCard(questions, callId) {
    const card = el('div', 'questions');
    card.dataset.callId = callId;
    const multi = questions.length > 1;
    const picked = questions.map(() => new Set());
    const typed = questions.map(() => '');
    const answered = (qi) => picked[qi].size > 0 || typed[qi].trim() !== '';
    const valid = (qi) => questions[qi].kind !== 'radio' || answered(qi);
    let at = 0;
    const step = el('span', 'q-step');
    card.append(questionHead(multi ? 'Questions' : 'Question', multi ? step : null));

    const tabs = el('div', 'q-tabs');
    tabs.setAttribute('role', 'tablist');
    const panels = el('div', 'q-panels');
    const tabEls = [];
    const panelEls = [];
    questions.forEach((q, qi) => {
      const id = `${callId}-${qi}`;
      const tab = button('q-tab', [el('span', 'q-num', String(qi + 1)), el('span', 'q-label', q.text)], () => go(qi));
      tab.id = `qt-${id}`;
      tab.title = q.text;
      tab.setAttribute('role', 'tab');
      tab.setAttribute('aria-controls', `qp-${id}`);
      tabEls.push(tab);
      tabs.append(tab);

      const panel = el('div', 'q-panel');
      panel.id = `qp-${id}`;
      panel.setAttribute('role', 'tabpanel');
      panel.setAttribute('aria-labelledby', `qt-${id}`);
      const fs = el('fieldset', 'question');
      const legend = el('legend', null, q.text);
      fs.append(legend, el('div', 'q-hint', q.kind === 'radio' ? 'Pick one, or type your own answer.' : 'Pick any that apply, and add your own if needed.'));
      const opts = el('div', 'q-options');
      q.options.forEach((opt, oi) => {
        const label = el('label', 'option');
        const input = el('input');
        input.type = q.kind === 'radio' ? 'radio' : 'checkbox';
        input.name = id;
        input.value = opt;
        input.addEventListener('change', () => {
          if (q.kind === 'radio') picked[qi].clear();
          input.checked ? picked[qi].add(opt) : picked[qi].delete(opt);
          sync();
          if (q.kind === 'radio' && input.checked && multi && qi < questions.length - 1 && !typed[qi].trim()) setTimeout(() => go(qi + 1), 180);
        });
        const rec = (q.recommended || []).includes(opt);
        if (rec) label.classList.add('recommended');
        label.append(input, el('span', 'opt-text', opt), ...(rec ? [el('span', 'md-badge', 'Recommended')] : []), el('kbd', 'opt-key', String(oi + 1)));
        opts.append(label);
      });
      const area = el('textarea', 'q-other');
      area.rows = 1;
      area.maxLength = 1000;
      area.placeholder = q.kind === 'radio' ? 'Other answer…' : 'Add details or another answer…';
      area.setAttribute('aria-label', `Your own answer to: ${q.text}`);
      area.addEventListener('input', () => {
        typed[qi] = area.value;
        area.style.height = 'auto';
        area.style.height = `${Math.min(area.scrollHeight, 160)}px`;
        if (q.kind === 'radio' && area.value.trim() && picked[qi].size) {
          picked[qi].clear();
          for (const i of opts.querySelectorAll('input')) i.checked = false;
        }
        sync();
      });
      fs.append(opts, area);
      panel.append(fs);
      panel.addEventListener('keydown', (e) => {
        if (e.target === area || e.altKey || e.ctrlKey || e.metaKey) return;
        const n = Number(e.key);
        const box = opts.querySelectorAll('input')[n - 1];
        if (!box) return;
        e.preventDefault();
        box.checked = q.kind === 'radio' ? true : !box.checked;
        box.dispatchEvent(new Event('change'));
        box.focus();
      });
      panelEls.push(panel);
      panels.append(panel);
    });
    tabs.addEventListener('keydown', (e) => {
      const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (!d) return;
      e.preventDefault();
      go((at + d + questions.length) % questions.length);
      tabEls[at].focus();
    });
    if (multi) card.append(tabs);
    card.append(panels);

    const back = button('btn secondary', [icon('arrow-left'), 'Back'], () => go(at - 1));
    const next = button('btn secondary', ['Next', icon('arrow-right')], () => go(at + 1));
    const send = button('btn', [icon('send'), 'Send answers'], submit);
    const skip = button('btn text', 'Skip', () => finish(null));
    const note = el('span', 'q-note');
    const actions = el('div', 'actions');
    actions.append(skip, el('span', 'spacer'), note);
    if (multi) actions.append(back, next);
    // Every question has a recommendation: one click answers each with it.
    const recs = questions.map((q) => (q.recommended || []).filter((o) => q.options.includes(o)));
    if (recs.every((r) => r.length)) {
      actions.append(button('btn secondary', [icon('sparkle'), 'Proceed with recommendation'], () => {
        const out = {};
        questions.forEach((q, qi) => { out[q.id] = q.kind === 'radio' ? recs[qi].slice(0, 1) : recs[qi]; });
        finish(out, {});
      }, recs.map((r, qi) => `${questions[qi].text}: ${r.join(', ')}`).join('\n')));
    }
    actions.append(send);
    card.append(actions);

    card.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        questions.every((_, qi) => valid(qi)) ? submit() : go(questions.findIndex((_, qi) => !valid(qi)));
      }
    });

    function go(qi) {
      at = Math.max(0, Math.min(questions.length - 1, qi));
      tabEls.forEach((t, i) => {
        const on = i === at;
        t.classList.toggle('active', on);
        t.setAttribute('aria-selected', String(on));
        t.tabIndex = on ? 0 : -1;
      });
      panelEls.forEach((p, i) => { p.hidden = i !== at; });
      sync();
      panelEls[at].querySelector('input')?.focus({ preventScroll: true });
    }
    function sync() {
      tabEls.forEach((t, i) => t.classList.toggle('done', answered(i)));
      const left = questions.filter((_, qi) => !valid(qi)).length;
      step.textContent = `${at + 1} of ${questions.length}`;
      back.disabled = at === 0;
      next.disabled = at === questions.length - 1;
      send.disabled = left > 0;
      note.textContent = left ? `${left} left to answer` : '';
    }
    function submit() {
      if (questions.some((_, qi) => !valid(qi))) return;
      const out = {};
      const extra = {};
      questions.forEach((q, qi) => {
        out[q.id] = [...picked[qi]];
        if (typed[qi].trim()) extra[q.id] = typed[qi].trim();
      });
      finish(out, extra);
    }
    function finish(out, extra) {
      vscode.postMessage({ type: 'answerQuestions', callId, answers: out, other: extra });
      card.classList.add('sending');
      for (const c of card.querySelectorAll('button, input, textarea')) c.disabled = true;
    }
    go(0);
    return card;
  }
  function renderQuestions(m) {
    log.querySelector('.welcome')?.remove();
    current = null;
    const card = enter(questionCard(m.questions, null, m.callId));
    response().append(card);
    scroll(true);
    card.querySelector('.q-panel:not([hidden]) input')?.focus();
  }

  function renderApproval(m) {
    log.querySelector('.welcome')?.remove();
    current = null;
    const verb = { write: 'Allow edit', delete: 'Allow delete', execute: 'Allow command', network: 'Allow external tool' }[m.permission] || 'Allow tool';
    const card = enter(el('div', 'approval'));
    card.dataset.callId = m.callId;
    const head = el('div', 'approval-head');
    head.append(icon('shield'), el('span', null, `${verb}?`));
    card.append(head);
    card.append(el('div', 'detail', m.detail ? `${m.tool} · ${m.detail}` : m.tool));
    if (m.preview) {
      const d = el('details');
      if (m.preview.length < 600) d.open = true;
      d.append(el('summary', null, 'Details'), el('pre', null, m.preview));
      card.append(d);
    }
    let decided = false;
    const actions = el('div', 'actions');
    const decide = (decision) => {
      if (decided) return;
      decided = true;
      for (const b of actions.querySelectorAll('button')) b.disabled = true;
      vscode.postMessage({ type: 'approve', callId: m.callId, decision });
    };
    const split = el('div', 'split');
    const more = button('btn', icon('chevron-down'), () => openMenu(more, (menu) => {
      menuItem(menu, { icon: 'check', title: 'Allow once', onSelect: () => decide('allow') });
      menuItem(menu, { icon: 'clock', title: 'Allow for this session', desc: `Don't ask again for ${m.tool} until VS Code restarts.`, onSelect: () => decide('allowSession') });
      menuItem(menu, { icon: 'check-all', title: `Always allow ${m.tool}`, desc: 'Adds it to task-x.agent.allowTools.', onSelect: () => decide('always') });
    }), 'More allow options');
    more.setAttribute('aria-haspopup', 'menu');
    split.append(button('btn', 'Allow', () => decide('allow')), more);
    actions.append(split, button('btn secondary', 'Deny', () => decide('deny')));
    card.append(actions);
    response().append(card);
    scroll(true);
    split.firstChild.focus();
  }

  // ---------- Changed files ----------
  const changes = $('changes'), changesList = $('changesList'), toggle = $('changesToggle');
  let collapsed = (vscode.getState() || {}).changesCollapsed === true;
  const applyCollapsed = () => { changes.classList.toggle('collapsed', collapsed); toggle.setAttribute('aria-expanded', String(!collapsed)); };
  toggle.addEventListener('click', () => { collapsed = !collapsed; vscode.setState({ ...(vscode.getState() || {}), changesCollapsed: collapsed }); applyCollapsed(); });
  $('keepAll').addEventListener('click', () => vscode.postMessage({ type: 'keep' }));
  $('revertAll').addEventListener('click', () => vscode.postMessage({ type: 'revert' }));
  // Files appear here as the agent edits them; a file new to the list slides in.
  let shownChanges = new Set();
  function renderChanges(files) {
    const seen = shownChanges;
    shownChanges = new Set(files.map((f) => f.path));
    changes.hidden = !files.length;
    if (!files.length) return void changesList.replaceChildren();
    const added = files.reduce((n, f) => n + f.added, 0), removed = files.reduce((n, f) => n + f.removed, 0);
    $('changesTitle').textContent = `${files.length} file${files.length > 1 ? 's' : ''} changed`;
    $('changesStat').replaceChildren(el('span', 'add', `+${added}`), el('span', 'del', `-${removed}`));
    // Many files: the count only. Keep all and Undo all still act on every one of them.
    if (files.length > MAX_LISTED_FILES) {
      changesList.replaceChildren(el('li', 'change-many', `Too many files to list here (${files.length}). Keep all or Undo all, or review them in Source Control.`));
      return void applyCollapsed();
    }
    changesList.replaceChildren(...files.map((f) => {
      const li = el('li', `change ${f.status}${seen.has(f.path) ? '' : ' new'}`);
      const slash = f.path.lastIndexOf('/');
      const open = button('file-btn', [], () => vscode.postMessage({ type: 'diffFile', path: f.path }), `Show changes in ${f.path}`);
      open.append(icon('file'), el('span', 'fname', slash >= 0 ? f.path.slice(slash + 1) : f.path));
      if (slash >= 0) open.append(el('span', 'dir', f.path.slice(0, slash)));
      const stat = el('span', 'stat');
      stat.append(el('span', 'add', `+${f.added}`), el('span', 'del', `-${f.removed}`));
      const acts = el('span', 'acts');
      acts.append(
        button('action', icon('check'), () => vscode.postMessage({ type: 'keep', paths: [f.path] }), `Keep changes to ${f.path}`),
        button('btn small secondary file-undo', [icon('discard'), 'Undo'], (e) => { e.currentTarget.disabled = true; vscode.postMessage({ type: 'revert', paths: [f.path] }); }, `Undo the changes to ${f.path} only`),
      );
      li.append(open, stat, acts, el('span', 'letter', { added: 'A', deleted: 'D', modified: 'M' }[f.status]));
      return li;
    }));
    applyCollapsed();
  }

  // ---------- Toolbar state ----------
  // The running task's elapsed time and Stop sit in its tab at the top (see renderTabs).
  let lastBusy = false;
  const fmtWindow = (n) => (n >= 1e6 ? `${+(n / 1e6).toFixed(1)}M` : `${Math.round(n / 1000)}k`);
  function renderToolbar() {
    const modes = $('runModes');
    modes.hidden = !state.showModes;
    if (!modes.childElementCount) {
      for (const [mode, [label, glyph, hint]] of Object.entries(RUN_MODES)) {
        const control = button('run-mode', [icon(glyph), label], () => {
          vscode.postMessage({ type: 'selectRunMode', tab: activeTab, mode });
          input.focus();
        }, hint);
        control.dataset.mode = mode;
        modes.append(control);
      }
    }
    const mode = state.showModes && Object.hasOwn(RUN_MODES, state.mode) ? state.mode : 'agent';
    for (const control of modes.children) {
      control.setAttribute('aria-pressed', String(control.dataset.mode === mode));
      control.disabled = !!state.busy;
      if (control.dataset.mode === 'team') control.title = `Run up to ${state.maxParallel || 3} subagents in parallel per parent`;
    }
    if (state.busy !== lastBusy) { lastBusy = state.busy; if (!state.busy) log.querySelectorAll('.tool-stop').forEach((b) => b.remove()); }
    const modelName = (choice) => state.modelGroups.find((g) => g.kind === choice?.kind)?.models.find((m) => m.id === choice.model)?.displayName || choice?.model;
    const model = modelName(state.active) || 'Pick a model';
    const win = state.active?.window;
    const act = state.active;
    if (act?.model) tintBrand(modelBtn, act, act.model);
    else delete modelBtn.dataset.brand;
    modelBtn.replaceChildren(...(act?.model ? [icon(groupIcon(act), 'brand-icon')] : []), el('span', 'text', model), ...(win ? [el('span', 'model-window', fmtWindow(win))] : []), icon('chevron-down'));
    modelBtn.title = win ? `Model: ${model}. Context window: ${win.toLocaleString()} tokens.` : `Model: ${model}`;
    agentBtn.replaceChildren(icon('person'), el('span', 'text', state.agent || 'Custom agent'), icon('chevron-down'));
    agentBtn.title = state.agent ? `Agent: ${state.agent}. The next task runs as this agent, then resets to default. Start a message with @name to use another one.` : 'Pick a custom agent for the next task.';
    agentBtn.setAttribute('aria-label', agentBtn.title);
    agentBtn.classList.toggle('on', !!state.agent);
    agentBtn.disabled = state.busy;
    // Loop Mode shows only its Think and Loop models in place of the chat model.
    nightPlanBtn.hidden = nightLoopBtn.hidden = !state.night;
    modelBtn.hidden = !!state.night;
    nightPlanBtn.replaceChildren(icon('lightbulb'), el('span', 'text', `Think: ${modelName(state.nightPlanner) || 'none'}`), icon('chevron-down'));
    nightPlanBtn.title = `Loop Mode Think model: splits each request into a todo list in todo.md. None: the Loop model works on the whole request.`;
    nightLoopBtn.replaceChildren(icon('sync'), el('span', 'text', `Loop: ${state.nightWorker?.model || 'chat model'}`), icon('chevron-down'));
    nightLoopBtn.title = 'Loop Mode Loop model: works on one todo.md item per run, checks it off, and retries until each item is done. Unset: the chat model.';
    nightPlanBtn.disabled = nightLoopBtn.disabled = state.busy;
    for (const [b, m] of [[nightPlanBtn, state.nightPlanner], [nightLoopBtn, state.nightWorker]]) {
      if (m?.model) tintBrand(b, m, m.model);
      else delete b.dataset.brand;
    }
    const em = EDIT_MODES[state.editMode] ? state.editMode : 'auto';
    settingsBtn.dataset.mode = em;
    // An open lock on the chip says commands run without the sandbox.
    settingsBtn.replaceChildren(icon(EDIT_MODES[em][0]), el('span', 'text', EDIT_MODES[em][1]), ...(state.night ? [el('span', 'pick-badge', 'Loop')] : []), ...(state.chatMode ? [el('span', 'pick-badge mode-badge', state.chatMode)] : []), ...(state.sandbox === false ? [icon('unlock', 'no-sandbox')] : []), icon('chevron-down'));
    settingsBtn.title = `Edit mode: ${EDIT_MODES[em][1]}. ${EDIT_MODES[em][2]}${state.night ? ' Loop Mode is on.' : ''}${state.autoCommit || state.night ? ' Auto-commit is on.' : ''}${state.sandbox === false ? ' The sandbox is off.' : ''}${state.chatMode ? ` Chat mode: ${state.chatMode} (type / to change it).` : ''}`;
    settingsBtn.setAttribute('aria-label', `Chat settings. ${settingsBtn.title}`);
    const ef = EFFORTS[effortAt()];
    effortBtn.dataset.level = ef[0] || 'default';
    effortBtn.replaceChildren(icon(ef[3]), el('span', 'text', ef[0] ? ef[1] : 'Effort'), icon('chevron-down'));
    effortBtn.title = `Effort: ${ef[1]}. ${ef[2]}`;
    effortBtn.setAttribute('aria-label', effortBtn.title);
    modelBtn.disabled = state.busy;
    renderChrome();
    // A sleeping task (waiting for a wake-up): the button is a green Send, and a message wakes it.
    const asleep = state.busy && !!state.sleeping;
    const working = state.busy && !asleep;
    const look = working ? 'busy' : asleep ? 'sleeping' : 'idle';
    if (send.dataset.look !== look) {
      send.dataset.look = look;
      send.classList.remove('morph');
      void send.offsetWidth; // restart the icon transition
      send.classList.add('morph');
    }
    send.replaceChildren(working ? icon('debug-stop') : icon('arrow-up'));
    send.title = asleep ? `Sleeping until ${new Date(state.sleeping).toLocaleTimeString()}. Send a message to wake it (Enter)` : working ? 'Stop' : 'Send (Enter)';
    send.setAttribute('aria-label', send.title);
    send.classList.toggle('primary', !working && !asleep);
    send.classList.toggle('sleeping', asleep);
    progress.classList.toggle('busy', working);
    // While working, the input box gets the animated border (the top bar is no longer drawn).
    const form = $('form');
    form.classList.toggle('busy', working);
    form.setAttribute('aria-busy', String(working));
    input.placeholder = asleep
      ? 'The agent is sleeping. Enter wakes it with your message; Stop on the tab ends the task.'
      : working ? 'Steer this task or queue with Ctrl+Enter' : RUN_MODES[mode][2];
  }
  for (const b of [modelBtn, agentBtn, nightPlanBtn, nightLoopBtn, settingsBtn, effortBtn, mcpBtn]) { b.setAttribute('aria-haspopup', b === settingsBtn || b === effortBtn || b === mcpBtn ? 'dialog' : 'menu'); b.setAttribute('aria-expanded', 'false'); }

  // ---------- Context chips: the active file and selection that go with the message ----------
  const ctxRow = $('ctx'), indexBtn = $('indexBtn');
  // #7: the agent's plan, ticked off as it works. Collapses to one line; the open item shows first.
  let jobsOpen = true;
  let jobTimer;
  function renderJobs(jobs) {
    const box = $('jobs');
    clearInterval(jobTimer);
    box.hidden = !jobs.length;
    if (!jobs.length) return box.replaceChildren();
    const active = jobs.filter(j => j.endedMs === undefined).length;
    const failed = jobs.filter(j => j.endedMs !== undefined && j.state !== 'finished').length;
    const head = button('todos-head', [
      icon(jobsOpen ? 'chevron-down' : 'chevron-right'), icon('terminal', 'todos-icon'),
      el('span', 'todos-title', 'Background tasks'),
      ...(failed ? [el('span', 'job-alert', `${failed} to review`)] : []),
      el('span', 'todos-count', active ? `${active} active` : 'Done'),
    ], () => { jobsOpen = !jobsOpen; renderJobs(jobs); }, 'Toggle background tasks');
    head.setAttribute('aria-expanded', String(jobsOpen));
    const list = el('ul', 'todos-list job-list');
    list.hidden = !jobsOpen;
    const clocks = [];
    for (const job of jobs) {
      const row = el('li', 'job-row');
      const action = name => vscode.postMessage({ type: 'jobAction', id: job.id, action: name });
      const status = { queued: 'Queued', running: 'Running', finished: 'Done', failed: 'Failed', timedOut: 'Timed out', outdated: 'Outdated', cancelled: 'Stopped' }[job.state];
      const label = el('span', 'job-status', status);
      if (job.endedMs && job.state !== 'finished') label.classList.add('job-alert');
      const time = el('span', 'job-time', elapsed(job));
      const cmd = button('job-command', el('span', '', job.command), () => action('open'), job.command);
      cmd.disabled = !job.terminal || job.state === 'queued';
      row.append(label, cmd, time);
      if (!job.endedMs) {
        clocks.push(() => { time.textContent = elapsed(job); });
        row.append(button('action', icon('debug-stop'), () => action('stop'), 'Stop ' + job.command));
      }
      list.append(row);
    }
    if (jobsOpen && active) jobTimer = setInterval(() => clocks.forEach(update => update()), 1000);
    box.replaceChildren(head, list);
  }

  const todosBox = $('todos');
  let todosOpen = true;
  function renderTodos(list) {
    todosBox.hidden = !list?.length;
    if (!list?.length) return todosBox.replaceChildren();
    const done = list.filter((t) => t.status === 'completed').length;
    const now = list.find((t) => t.status === 'in_progress');
    const head = button('todos-head', [icon(todosOpen ? 'chevron-down' : 'chevron-right'), icon('checklist', 'todos-icon'), el('span', 'todos-title', now ? now.content : done === list.length ? 'All steps done' : 'Plan'), el('span', 'todos-count', `${done}/${list.length}`)], () => { todosOpen = !todosOpen; renderTodos(list); }, todosOpen ? 'Hide the plan' : 'Show the plan');
    head.setAttribute('aria-expanded', String(todosOpen));
    const bar = el('div', 'todos-bar');
    bar.style.setProperty('--done', `${(done / list.length) * 100}%`);
    const items = el('ol', 'todos-list');
    items.hidden = !todosOpen;
    for (const t of list) {
      const li = el('li', `todo ${t.status}`);
      li.append(icon(t.status === 'completed' ? 'pass-filled' : t.status === 'in_progress' ? 'loading codicon-modifier-spin' : 'circle-large-outline'), el('span', null, t.content));
      items.append(li);
    }
    todosBox.replaceChildren(head, bar, items);
  }
  // The subtasks of this chat, docked above the input: state, what each does now, time, and
  // Stop / Retry / Apply / Discard / Open. A row jumps to its card in the chat.
  const boardBox = $('board');
  const lanes = new Map();
  const dismissed = new Set();
  let boardOpen = true;
  let boardTimer = 0;
  // The board redraws on every subtask update; the message box sits outside that part, so typing
  // in it is never interrupted.
  const boardDyn = el('div', 'board-dyn');
  const compose = el('form', 'board-compose');
  const composeTo = el('span', 'board-to');
  const composeInput = el('input', 'board-input');
  composeInput.type = 'text';
  composeInput.maxLength = 4000;
  composeInput.setAttribute('aria-label', 'Message to the subtask');
  let composeFor = null;
  compose.append(
    composeTo, composeInput,
    button('action', icon('send'), () => compose.requestSubmit(), 'Send to this subtask'),
    button('action', icon('close'), () => closeCompose(), 'Close'),
  );
  compose.hidden = true;
  boardBox.append(boardDyn, compose);
  compose.addEventListener('submit', (e) => {
    e.preventDefault();
    const text = composeInput.value.trim();
    if (!text || !composeFor) return;
    vscode.postMessage({ type: 'steerLane', taskId: composeFor, text });
    closeCompose();
  });
  composeInput.addEventListener('keydown', (e) => { if (e.key === 'Escape') { e.preventDefault(); closeCompose(); } });
  function openCompose(it) {
    composeFor = it.taskId;
    composeTo.textContent = `To ${it.agent || it.name}:`;
    composeInput.placeholder = 'It reads this before its next step';
    compose.hidden = false;
    boardOpen = true;
    renderBoard();
    composeInput.focus();
  }
  function closeCompose() {
    composeFor = null;
    composeInput.value = '';
    compose.hidden = true;
    renderBoard();
  }
  const laneState = (it) => (it.status === 'running' ? 'run' : it.status === 'completed' ? 'ok' : it.status === 'cancelled' ? 'stop' : 'fail');
  const laneNow = (it) => {
    const last = it.steps[it.steps.length - 1];
    return last ? `${TOOL_LABELS[last.tool] || last.tool} ${last.detail || ''}`.trim() : 'Starting…';
  };
  const elapsed = (it) => {
    const s = Math.max(0, Math.round(((it.endedMs || Date.now()) - it.startedMs) / 1000));
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
  };
  const pendingMerge = (it) => it.worktree && it.files && it.status !== 'running' && (!it.merge || it.merge === 'conflict');
  const MERGE_TEXT = { merged: 'merged', conflict: 'merge conflict', discarded: 'discarded' };
  function jumpToLane(taskId) {
    const find = () => log.querySelector(`.lane[data-task-id="${CSS.escape(taskId)}"]`);
    let card = find();
    // A subtask of an earlier turn not drawn yet: draw back to it.
    while (!card && older.some((it) => it.kind === 'lane' && it.taskId === taskId)) {
      drawOlder();
      card = find();
    }
    if (!card) return vscode.postMessage({ type: 'openSubagent', taskId });
    card.scrollIntoView({ block: 'center', behavior: 'smooth' });
    card.classList.remove('flash');
    void card.offsetWidth;
    card.classList.add('flash');
  }
  // A failed or stopped subtask is retried by the lead agent: it steers a running task, or starts one.
  function retryLane(it) {
    const why = it.error ? ` It ended with: ${it.error.split('\n')[0].slice(0, 300)}` : '';
    vscode.postMessage({ type: 'send', text: `Run the subtask "${it.agent || it.name}" again.${why}\n\nIts goal: ${it.objective}`, queue: false, images: [] });
  }
  function boardRow(it) {
    const st = laneState(it);
    const li = el('li', 'board-row');
    li.dataset.state = st;
    li.dataset.role = it.role;
    const stateIcon = { run: 'loading codicon-modifier-spin', ok: 'pass-filled', fail: 'error', stop: 'circle-slash' }[st];
    const main = button('board-main', [icon(stateIcon, 'board-state'), el('span', 'board-name', it.agent || it.name), el('span', 'board-model', it.model || '')], () => jumpToLane(it.taskId), 'Show its card in the chat');
    const steps = (it.hidden || 0) + it.steps.length;
    const meta = el('span', 'board-meta', `${steps} step${steps === 1 ? '' : 's'}${it.cost ? ` · ${it.cost}` : ''}`);
    const time = el('span', 'board-time', it.startedMs ? elapsed(it) : '');
    if (it.startedMs) time.dataset.taskId = it.taskId;
    const acts = el('span', 'board-acts');
    if (st === 'run' && it.stoppable !== false) {
      const msg = button(`action${composeFor === it.taskId ? ' on' : ''}`, icon('comment'), () => (composeFor === it.taskId ? closeCompose() : openCompose(it)), 'Send this subtask a message');
      acts.append(msg, button('action stop-btn', icon('debug-stop'), () => vscode.postMessage({ type: 'stopLane', taskId: it.taskId }), 'Stop this subtask'));
    }
    if (st === 'fail' || st === 'stop') acts.append(button('action', icon('refresh'), () => retryLane(it), 'Ask the agent to run this subtask again'));
    if (pendingMerge(it)) {
      acts.append(
        button('action', icon('check'), () => vscode.postMessage({ type: 'applyWorktree', name: it.worktree }), 'Apply its worktree to the working tree'),
        button('action', icon('trash'), () => vscode.postMessage({ type: 'discardWorktree', name: it.worktree }), 'Discard its worktree'),
      );
    }
    acts.append(button('action', icon('open-preview'), () => vscode.postMessage({ type: 'openSubagent', taskId: it.taskId }), 'Open its full activity in a tab'));
    const line = el('div', 'board-line');
    line.append(main, el('span', 'spacer'), meta, time, acts);
    let what;
    if (st === 'run') what = laneNow(it);
    else if (st === 'ok') what = it.files ? `${it.files} file${it.files > 1 ? 's' : ''} +${it.added || 0} −${it.removed || 0}` : 'No file changes';
    else what = it.error ? it.error.split('\n')[0] : LANE_STATUS[it.status] || it.status;
    if (it.merge) what += ` · ${MERGE_TEXT[it.merge]}`;
    const detail = el('div', `board-detail${st === 'run' && !it.steps.length ? ' starting' : ''}`, what);
    detail.title = it.error || it.objective;
    li.append(line, detail);
    if (st === 'run') li.append(el('div', 'board-progress'));
    return li;
  }
  function renderBoard() {
    const all = [...lanes.values()].filter((it) => !dismissed.has(it.taskId));
    clearInterval(boardTimer);
    boardTimer = 0;
    // The message box closes when its subtask stops running.
    if (composeFor && lanes.get(composeFor)?.status !== 'running') {
      composeFor = null;
      composeInput.value = '';
      compose.hidden = true;
    }
    boardBox.hidden = !all.length;
    if (!all.length) return boardDyn.replaceChildren();
    const running = all.filter((it) => it.status === 'running');
    const n = (s) => all.filter((it) => laneState(it) === s).length;
    const parts = [[running.length, 'running'], [n('ok'), 'done'], [n('fail'), 'failed'], [n('stop'), 'stopped']].filter(([c]) => c).map(([c, w]) => `${c} ${w}`);
    const head = el('div', 'board-head');
    const toggle = button('board-toggle', [icon(boardOpen ? 'chevron-down' : 'chevron-right'), icon(running.length ? 'loading' : 'organization', running.length ? 'codicon-modifier-spin board-icon' : 'board-icon'), el('span', 'board-title', 'Subtasks'), el('span', 'board-count', parts.join(' · '))], () => { boardOpen = !boardOpen; renderBoard(); }, boardOpen ? 'Hide the subtasks' : 'Show the subtasks');
    toggle.setAttribute('aria-expanded', String(boardOpen));
    head.append(toggle);
    const stoppable = running.filter((it) => it.stoppable !== false);
    if (stoppable.length > 1) head.append(button('btn small secondary', [icon('debug-stop'), 'Stop all'], () => stoppable.forEach((it) => vscode.postMessage({ type: 'stopLane', taskId: it.taskId })), 'Stop every running subtask'));
    if (!running.length) head.append(button('action', icon('clear-all'), () => { all.forEach((it) => dismissed.add(it.taskId)); renderBoard(); }, 'Hide the finished subtasks'));
    const bar = el('div', 'todos-bar board-bar');
    bar.style.setProperty('--done', `${((all.length - running.length) / all.length) * 100}%`);
    const list = el('ul', 'board-list');
    list.hidden = !boardOpen;
    for (const it of all) list.append(boardRow(it));
    boardDyn.replaceChildren(head, bar, list);
    if (running.length) {
      boardTimer = setInterval(() => {
        for (const t of boardBox.querySelectorAll('.board-time[data-task-id]')) {
          const it = lanes.get(t.dataset.taskId);
          if (it) t.textContent = elapsed(it);
        }
      }, 1000);
    }
  }
  // Messages waiting for the running task; each one is sent when the one before it finishes.
  const queueBox = $('queue');
  // Steers the agent has not read yet come first (arrow), then queued messages (clock).
  // Each waiting message can be edited in place (Enter saves, Escape cancels) or removed.
  function renderQueue(items, steering = []) {
    const rows = [...steering.map((t, i) => ['steer', i, t]), ...items.map((t, i) => ['queue', i, t])];
    // A message being edited keeps its editor while the list redraws.
    const editing = queueBox.querySelector('.queued.editing');
    const keep = editing && rows.find(([k, i]) => k === editing.dataset.kind && String(i) === editing.dataset.index) ? editing : null;
    queueBox.replaceChildren(...rows.map(([kind, i, t]) => {
      if (keep && keep.dataset.kind === kind && keep.dataset.index === String(i)) return keep;
      const row = el('div', `queued is-${kind}`);
      row.dataset.kind = kind;
      row.dataset.index = String(i);
      const save = (text) => vscode.postMessage({ type: 'editWaiting', kind, index: i, text });
      const text = el('span', 'queued-text', t);
      const edit = () => {
        row.classList.add('editing');
        const box = el('textarea', 'queued-edit');
        box.value = t;
        box.rows = Math.min(6, t.split('\n').length);
        box.setAttribute('aria-label', kind === 'steer' ? 'Edit the message for the running task' : 'Edit the queued message');
        const done = (ok) => { row.classList.remove('editing'); if (ok && box.value.trim() !== t) save(box.value); else renderQueue(items, steering); };
        box.addEventListener('keydown', (e) => {
          if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); done(true); }
          else if (e.key === 'Escape') { e.preventDefault(); done(false); }
        });
        box.addEventListener('blur', () => { if (row.classList.contains('editing')) done(true); });
        text.replaceWith(box);
        tools.replaceChildren(button('action', icon('check'), () => done(true), 'Save'), button('action', icon('close'), () => done(false), 'Cancel'));
        tools.querySelectorAll('button').forEach((b) => b.addEventListener('mousedown', (e) => e.preventDefault()));
        box.focus();
        box.setSelectionRange(box.value.length, box.value.length);
      };
      const tools = el('span', 'queued-tools');
      tools.append(button('action', icon('edit'), edit, 'Edit message'), button('action', icon('trash'), () => save(''), kind === 'steer' ? 'Remove: the task will not read it' : 'Remove from the queue'));
      row.append(icon(kind === 'steer' ? 'arrow-right' : 'clock'), text, tools);
      row.title = kind === 'steer' ? 'The running task reads this at its next step. Edit or remove it until then.' : 'Sent when the running task finishes.';
      text.addEventListener('dblclick', edit);
      return row;
    }));
    queueBox.hidden = !rows.length;
  }
  function renderContext(m) {
    ctxRow.replaceChildren();
    ctxRow.hidden = !m.file;
    if (!m.file) return;
    const chip = el('span', 'ctx-chip' + (m.include ? '' : ' off'));
    const name = m.file.split('/').pop();
    chip.title = m.include ? `${m.file}${m.selection ? `, lines ${m.selection.start}-${m.selection.end}` : ''} is sent with your message` : `${m.file} is not sent`;
    chip.append(icon(m.selection ? 'selection' : 'file'), el('span', 'ctx-name', name));
    if (m.selection) chip.append(el('span', 'ctx-lines', m.selection.start === m.selection.end ? `L${m.selection.start}` : `L${m.selection.start}-${m.selection.end}`));
    const toggle = button('ctx-toggle', icon(m.include ? 'eye' : 'eye-closed'), () => vscode.postMessage({ type: 'toggleEditor', include: !m.include }), m.include ? 'Do not send the current file' : 'Send the current file');
    toggle.setAttribute('aria-pressed', String(m.include));
    chip.append(toggle);
    ctxRow.append(chip, el('span', 'ctx-hint', 'Type @ for files, # for problems, changes, terminal'));
  }
  const fmtCount = (n) => (n >= 10_000 ? `${Math.round(n / 1000)}k` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
  function renderIndex() {
    const ix = state.index || { state: 'none' };
    indexBtn.hidden = ix.state === 'none';
    indexBtn.classList.toggle('busy', ix.state === 'indexing');
    indexBtn.classList.toggle('bad', ix.state === 'failed');
    if (ix.state === 'indexing') {
      indexBtn.replaceChildren(icon('loading', 'codicon-modifier-spin'), el('span', 'text', ix.phase === 'graph' ? 'Graph…' : `${fmtCount(ix.files)} files`));
      indexBtn.title = ix.phase === 'graph' ? 'Building the project graph' : `Indexing: ${ix.files} files seen, ${ix.parsed} parsed`;
    } else if (ix.state === 'ready') {
      indexBtn.replaceChildren(icon('type-hierarchy'), el('span', 'text', `${fmtCount(ix.files)}`));
      const g = ix.graph;
      indexBtn.title = `Indexed ${ix.files} files and ${ix.symbols} symbols${g ? `. Graph: ${g.modules} modules, ${g.importEdges} imports, ${g.referenceEdges} symbol links, ${g.cycles} import cycles` : ''}. Click to open the project graph.`;
    } else if (ix.state === 'failed') {
      indexBtn.replaceChildren(icon('warning'), el('span', 'text', 'Index'));
      indexBtn.title = `Indexing failed: ${ix.error}`;
    }
    indexBtn.setAttribute('aria-label', indexBtn.title);
  }
  indexBtn.addEventListener('click', () => vscode.postMessage({ type: 'showGraph' }));

  // Context meter: how full the model's context window was on the last request.
  const meter = $('ctxMeter');
  function renderMeter(used, window) {
    if (!window) { meter.hidden = true; return; }
    const pct = Math.min(100, Math.round((used / window) * 100));
    meter.hidden = false;
    meter.style.setProperty('--pct', String(pct));
    meter.dataset.level = pct >= 85 ? 'high' : pct >= 60 ? 'mid' : 'low';
    meter.replaceChildren(el('span', 'ring'), el('span', 'meter-text', `${pct}%`));
    meter.title = `Context: ${fmtCount(used)} of ${fmtCount(window)} tokens. Older parts are compressed automatically when it fills up.`;
    meter.setAttribute('aria-valuenow', String(pct));
    meter.setAttribute('aria-label', meter.title);
  }

  // Token counter above the input: what this chat's task sent and got back so far.
  const tokenBar = $('tokenBar');
  // Live: the runtime's totals arrive after each model turn; between them the output count grows with
  // the streamed text (about 4 characters a token, marked "~"), and every number counts up to its value.
  const CHARS_PER_TOKEN = 4, COUNT_MS = 450;
  let tokBase = { input: 0, output: 0, cached: 0 }, tokLiveChars = 0, tokShown = { input: 0, output: 0, cached: 0, total: 0 }, tokAnim = 0, tokChips = null, tokPaintRaf = 0;
  const tokLive = () => Math.ceil(tokLiveChars / CHARS_PER_TOKEN);
  function renderTokens({ input: inp = 0, output = 0, cached = 0 } = {}) {
    tokBase = { input: inp, output, cached };
    tokLiveChars = 0;
    if (tokPaintRaf) { cancelAnimationFrame(tokPaintRaf); tokPaintRaf = 0; }
    paintTokens();
  }
  function liveTokens(text) {
    tokLiveChars += text.length;
    if (!tokPaintRaf) {
      tokPaintRaf = requestAnimationFrame(() => {
        tokPaintRaf = 0;
        paintTokens();
      });
    }
  }
  function tokChip(cls, ic, label) {
    const c = el('span', `tok-chip ${cls}`);
    const num = el('span', 'tok-num', '0');
    c.append(icon(ic), el('span', 'tok-label', label), num);
    return { c, num };
  }
  function paintTokens() {
    const live = tokLive();
    const want = { input: tokBase.input, output: tokBase.output + live, cached: tokBase.cached };
    want.total = want.input + want.output;
    tokenBar.hidden = !(want.total || state.busy);
    if (tokenBar.hidden) { tokChips = null; tokShown = { input: 0, output: 0, cached: 0, total: 0 }; return tokenBar.replaceChildren(); }
    if (!tokChips) {
      tokChips = { dot: el('span', 'tok-live'), input: tokChip('in', 'arrow-up', 'Input'), output: tokChip('out', 'arrow-down', 'Output'), cached: tokChip('cached', 'database', 'Cached'), total: tokChip('total', 'symbol-numeric', 'Total') };
      tokChips.dot.title = 'Live: the counts grow while the model writes.';
      tokenBar.replaceChildren(tokChips.dot, tokChips.input.c, tokChips.output.c, tokChips.cached.c, tokChips.total.c);
    }
    tokChips.dot.hidden = !state.busy;
    tokChips.cached.c.hidden = !want.cached;
    tokChips.input.c.title = `${want.input.toLocaleString()} input tokens sent to the model in this chat.`;
    tokChips.output.c.title = `${tokBase.output.toLocaleString()} output tokens the model wrote in this chat${live ? `, plus about ${live.toLocaleString()} in the reply that streams now` : ''}.`;
    tokChips.cached.c.title = `${want.cached.toLocaleString()} input tokens (${Math.min(100, Math.round((want.cached / Math.max(1, want.input)) * 100))}%) came from the prompt cache.`;
    tokChips.total.c.title = `${want.total.toLocaleString()} tokens in total.`;
    tokenBar.setAttribute('aria-label', `Tokens: ${fmtCount(want.input)} input, ${fmtCount(want.output)} output${want.cached ? `, ${fmtCount(want.cached)} cached` : ''}`);
    // Count up from the numbers on screen to the new ones.
    cancelAnimationFrame(tokAnim);
    const from = { ...tokShown }, t0 = performance.now();
    const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
    const frame = (now) => {
      const p = reduce ? 1 : Math.min(1, (now - t0) / COUNT_MS), ease = 1 - (1 - p) ** 3;
      for (const k of ['input', 'output', 'cached', 'total']) {
        tokShown[k] = Math.round(from[k] + (want[k] - from[k]) * ease);
        tokChips[k].num.textContent = `${live && (k === 'output' || k === 'total') ? '~' : ''}${fmtCount(tokShown[k])}`;
      }
      if (p < 1) tokAnim = requestAnimationFrame(frame);
    };
    tokAnim = requestAnimationFrame(frame);
  }

  // Elapsed time as m:ss (or h:mm:ss); the running tab's timer ticks once a second.
  const fmtTime = (s) => {
    const pad = (n) => String(n).padStart(2, '0');
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
    return h ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
  };
  setInterval(() => {
    for (const t of document.querySelectorAll('.tab-time[data-started]')) t.textContent = fmtTime(Math.max(0, Math.floor((Date.now() - Number(t.dataset.started)) / 1000)));
  }, 1000);
  // ---------- Tabs: chats and subagents, like browser tabs, then History ----------
  const strip = $('tabStrip'), historyTab = $('tabHistory'), historyBox = $('history');
  let tabs = [], activeTab = null;
  function showView(v) {
    document.body.dataset.view = v;
    historyTab.setAttribute('aria-selected', String(v === 'history'));
    historyTab.tabIndex = v === 'history' ? 0 : -1;
    renderTabs();
    historyBox.hidden = v !== 'history';
    if (v === 'history') {
      if (!historyBox.childElementCount) historyBox.append(el('div', 'history-empty', 'Loading…'));
      vscode.postMessage({ type: 'listTasks' });
    } else if (document.body.dataset.tabKind !== 'subagent') input.focus();
  }
  const TAB_STATUS = { running: 'Running', sleeping: 'Sleeping', completed: 'Done', failed: 'Failed', cancelled: 'Stopped' };
  function renderTabs() {
    const onChat = document.body.dataset.view !== 'history';
    const cur = tabs.find((t) => t.id === activeTab);
    const hadFocus = strip.contains(document.activeElement);
    document.body.dataset.tabKind = cur?.kind || 'chat';
    strip.replaceChildren(...tabs.map((t) => {
      const on = onChat && t.id === activeTab;
      const tab = el('div', `chat-tab ${t.kind}${t.preview ? ' preview' : ''}`);
      tab.dataset.id = t.id;
      if (t.role) tab.dataset.role = t.role;
      if (t.status) tab.dataset.status = t.status;
      tab.setAttribute('role', 'tab');
      tab.setAttribute('aria-selected', String(on));
      tab.setAttribute('aria-controls', 'log');
      tab.tabIndex = on ? 0 : -1;
      const what = t.kind === 'subagent' ? `Subagent ${t.title} (${t.role || 'agent'})` : `Agent chat: ${t.title}`;
      const until = t.status === 'sleeping' && t.until ? ` until ${new Date(t.until).toLocaleTimeString()}` : '';
      tab.title = t.status ? `${what} · ${TAB_STATUS[t.status] || t.status}${until}` : what;
      const mark = t.status === 'running' ? icon('loading', 'codicon-modifier-spin tab-icon')
        : t.status === 'sleeping' ? icon('clock', 'tab-icon tab-sleeping')
        : icon(t.kind === 'subagent' ? ROLE_ICONS[t.role] || 'person' : 'task-x', 'tab-icon');
      const close = button('tab-close', icon('close'), (e) => { e.stopPropagation(); closeTab(t.id); }, `Close ${t.title}`);
      close.tabIndex = -1;
      tab.append(mark, el('span', 'tab-title', t.title));
      if (t.jobs) {
        const count = el('span', 'todos-count', String(t.jobs));
        count.title = t.jobs === 1 ? '1 background task' : `${t.jobs} background tasks`;
        tab.title += ' · ' + count.title;
        tab.append(count);
      }
      // The running chat: its elapsed time, and Stop in place of Close.
      if (t.started) {
        const time = el('span', 'tab-time');
        time.dataset.started = String(t.started);
        time.textContent = fmtTime(Math.max(0, Math.floor((Date.now() - t.started) / 1000)));
        const stop = button('tab-stop', icon('debug-stop'), (e) => { e.stopPropagation(); vscode.postMessage({ type: 'cancel', tab: t.id }); }, 'Stop the running task of this tab');
        stop.tabIndex = -1;
        tab.append(time, stop);
      } else if (t.preview) {
        // The shared preview tab: Pin keeps it on the strip after the run ends.
        const pin = button('tab-close', icon('pin'), (e) => { e.stopPropagation(); vscode.postMessage({ type: 'pinTab', id: t.id }); }, `Keep ${t.title} open`);
        pin.tabIndex = -1;
        tab.append(pin, close);
      } else tab.append(close);
      tab.addEventListener('click', () => selectTab(t.id));
      tab.addEventListener('auxclick', (e) => { if (e.button === 1) { e.preventDefault(); closeTab(t.id); } });
      return tab;
    }));
    const sel = strip.querySelector('[aria-selected="true"]');
    sel?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    if (hadFocus) (sel || strip.querySelector('.chat-tab'))?.focus();
  }
  // Each chat tab keeps its own unsent draft: the text typed and the images attached. The text is
  // kept in the webview state too, so it survives a reload; images stay in memory only.
  const drafts = new Map(Object.entries(vscode.getState()?.drafts ?? {}).map(([id, text]) => [id, { text, attachments: [] }]));
  const tabScrolls = new Map();
  function saveDrafts() {
    const text = Object.fromEntries([...drafts].filter(([, d]) => d.text).map(([id, d]) => [id, d.text]));
    vscode.setState({ ...(vscode.getState() || {}), drafts: text });
  }
  function swapDraft(from, to) {
    if (from === to) return;
    if (from) {
      tabScrolls.set(from, { top: log.scrollTop, stick });
      if (input.value || attachments.length) drafts.set(from, { text: input.value, attachments });
      else drafts.delete(from);
    }
    histIndex = -1;
    histDraft = '';
    if (typeof closeSlash === 'function' && slashOpen) closeSlash();
    const d = drafts.get(to);
    input.value = d?.text ?? '';
    attachments = d?.attachments ?? [];
    renderAttachments();
    autosize();
    syncRefiningUi(to);
    saveDrafts();
  }
  function selectTab(id) {
    if (id !== activeTab) {
      swapDraft(activeTab, id);
      activeTab = id;
      vscode.postMessage({ type: 'selectTab', id });
    }
    showView('chat');
  }
  function closeTab(id) { vscode.postMessage({ type: 'closeTab', id }); }
  const activityBtn = $('activityBtn'), activityBadge = $('activityBadge');
  activityBtn?.addEventListener('click', () => vscode.postMessage({ type: 'openActivity' }));
  function renderActivity(agents = 0, terminals = 0) {
    if (!activityBtn || !activityBadge) return;
    const total = agents + terminals;
    activityBadge.textContent = String(total);
    activityBadge.hidden = total === 0;
    activityBtn.classList.toggle('live', total > 0);
    activityBtn.title = total
      ? `Open Agents & Terminals panel (${agents} active agent${agents === 1 ? '' : 's'}, ${terminals} running terminal${terminals === 1 ? '' : 's'})`
      : 'Open Agents & Terminals panel';
  }
  historyTab.addEventListener('click', () => showView('history'));
  $('views').addEventListener('keydown', (e) => {
    const all = [...strip.querySelectorAll('.chat-tab'), historyTab];
    const at = all.indexOf(document.activeElement);
    if (at < 0) return;
    if ((e.key === 'Delete' || e.key === 'Backspace') && at < all.length - 1) { e.preventDefault(); return closeTab(all[at].dataset.id); }
    if ((e.key === 'Enter' || e.key === ' ') && at < all.length - 1) { e.preventDefault(); return all[at].click(); }
    const d = { ArrowLeft: -1, ArrowRight: 1, Home: -at, End: all.length - 1 - at }[e.key];
    if (d === undefined) return;
    e.preventDefault();
    const next = all[(at + d + all.length) % all.length];
    next.focus();
    next.click();
  });
  $('newChat').addEventListener('click', () => vscode.postMessage({ type: 'newTab' }));

  // Saved tasks, newest first, grouped by day.
  const STATUS_ICONS = { completed: 'pass-filled', running: 'loading codicon-modifier-spin', cancelled: 'circle-slash', failed: 'error' };
  function dayGroup(ms) {
    const d = new Date(ms), now = new Date();
    const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
    if (ms >= start) return 'Today';
    if (ms >= start - 86_400_000) return 'Yesterday';
    if (ms >= start - 6 * 86_400_000) return 'Last 7 days';
    if (d.getFullYear() === now.getFullYear()) return d.toLocaleString(undefined, { month: 'long' });
    return String(d.getFullYear());
  }
  const SORTS = {
    recent: ['Newest first', (a, b) => b.updatedMs - a.updatedMs],
    oldest: ['Oldest first', (a, b) => a.updatedMs - b.updatedMs],
    title: ['Title A–Z', (a, b) => a.title.localeCompare(b.title, undefined, { sensitivity: 'base', numeric: true }) || b.updatedMs - a.updatedMs],
  };
  let historySort = SORTS[vscode.getState()?.historySort] ? vscode.getState().historySort : 'recent';
  let lastTasks = null;
  function historyHead(count) {
    const head = el('div', 'history-head');
    const sel = el('select', 'history-sort');
    sel.setAttribute('aria-label', 'Sort history');
    for (const [k, [label]] of Object.entries(SORTS)) {
      const o = el('option', '', label);
      o.value = k;
      o.selected = k === historySort;
      sel.append(o);
    }
    sel.addEventListener('change', () => {
      historySort = sel.value;
      vscode.setState({ ...(vscode.getState() || {}), historySort });
      renderTasks(lastTasks);
      historyBox.querySelector('.history-sort')?.focus();
    });
    head.append(el('span', 'history-count', `${count} chat${count === 1 ? '' : 's'}`), el('span', 'spacer'), sel,
      button('btn small history-clear', [icon('trash'), 'Clear all'], () => vscode.postMessage({ type: 'clearHistory' }), 'Delete all saved chats'));
    return head;
  }
  function renderTasks(m) {
    lastTasks = m;
    historyBox.replaceChildren();
    if (m.error) return void historyBox.append(el('div', 'history-empty', `Could not load history: ${m.error}`));
    if (!m.tasks.length) return void historyBox.append(el('div', 'history-empty', 'No saved chats yet.'));
    historyBox.append(historyHead(m.tasks.length));
    const tasks = [...m.tasks].sort(SORTS[historySort][1]);
    let group = null, list = null;
    tasks.forEach((t, i) => {
      const g = historySort === 'title' ? '' : dayGroup(t.updatedMs);
      if (!list || g !== group) {
        group = g;
        if (g) historyBox.append(el('div', 'history-group', g));
        list = el('div', 'history-list');
        historyBox.append(list);
      }
      const [name, ...mods] = (STATUS_ICONS[t.status] || 'warning').split(' ');
      const item = el('div', 'history-item' + (t.id === m.current ? ' current' : ''));
      item.style.setProperty('--i', String(Math.min(i, 20)));
      const row = button('history-row', [], () => vscode.postMessage({ type: 'openTask', id: t.id }), t.title);
      const del = button('history-delete', icon('trash'), () => {
        m.tasks = m.tasks.filter((x) => x.id !== t.id);
        renderTasks(m);
        vscode.postMessage({ type: 'deleteTask', id: t.id });
      }, `Delete "${t.title}"`);
      item.append(row, del);
      const time = new Date(t.updatedMs);
      const when = g === 'Today' || g === 'Yesterday' ? time.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' }) : time.toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
      const meta = [t.files ? `${t.files} file${t.files > 1 ? 's' : ''}` : '', when].filter(Boolean).join(' · ');
      const text = el('span', 'history-text');
      text.append(el('span', 'history-title', t.title), el('span', 'history-meta', meta));
      row.append(icon(name, ['status', t.status, ...mods].join(' ')), text);
      list.append(item);
    });
  }

  // ---------- Copy ----------
  const copyText = (text) => navigator.clipboard.writeText(text).catch(() => vscode.postMessage({ type: 'copyText', text }));
  // Cmd/Ctrl+C on selected transcript text; the input keeps its native copy.
  document.addEventListener('keydown', (e) => {
    if (!(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== 'c' || e.target === input) return;
    const text = getSelection()?.toString();
    if (text) { e.preventDefault(); copyText(text); }
  });

  // ---------- Input & live backtick/markdown formatting ----------
  const FENCE = '```';
  const fenceOpen = (text) => (text.split(FENCE).length - 1) % 2 === 1;
  const inlineCodeOpen = (text) => {
    const clean = text.replace(/```[\s\S]*?(?:```|$)/g, '');
    return (clean.split('`').length - 1) % 2 === 1;
  };
  let lastBackdropVal = null;
  let lastInputHeight = '';
  const appendInlineFmt = (frag, line) => {
    // Highlights `inline code`, **bold**, and /slash @mention #context without changing glyph metrics.
    const re = /(`[^`\n]+`)|(\*\*[^*\n]+\*\*)|((?:^|\s)(?:\/[\w.:-]+|@[\w./:-]+|#[\w:.-]+))/g;
    let last = 0, m;
    while ((m = re.exec(line))) {
      if (m.index > last) frag.append(document.createTextNode(line.slice(last, m.index)));
      if (m[1]) {
        const inner = m[1].slice(1, -1);
        frag.append(el('span', 'fmt-tick', '`'), el('span', 'fmt-code', inner), el('span', 'fmt-tick', '`'));
      } else if (m[2]) {
        frag.append(el('span', 'fmt-bold', m[2]));
      } else if (m[3]) {
        const lead = /^\s/.exec(m[3])?.[0] || '';
        if (lead) frag.append(document.createTextNode(lead));
        frag.append(el('span', 'fmt-token', m[3].slice(lead.length)));
      }
      last = re.lastIndex;
    }
    if (last < line.length) frag.append(document.createTextNode(line.slice(last)));
  };
  const syncBackdropScroll = () => {
    if (!inputBackdrop) return;
    inputBackdrop.scrollTop = input.scrollTop;
    inputBackdrop.scrollLeft = input.scrollLeft;
  };
  const syncCodeBtn = () => {
    if (!codeBtn) return;
    const before = input.value.slice(0, input.selectionStart);
    codeBtn.classList.toggle('active', fenceOpen(before) || inlineCodeOpen(before));
  };
  const syncBackdrop = () => {
    if (!inputBackdrop || !composerWrap) return;
    const val = input.value;
    const hasRich = val.length > 0 && val.length <= 24_000 && /[`*/@#]/.test(val);
    composerWrap.classList.toggle('rich', hasRich);
    if (!hasRich) {
      if (lastBackdropVal !== '') { inputBackdrop.replaceChildren(); lastBackdropVal = ''; }
      syncCodeBtn();
      return;
    }
    if (val === lastBackdropVal) { syncCodeBtn(); return; }
    lastBackdropVal = val;
    const frag = document.createDocumentFragment();
    const lines = val.split('\n');
    let inFence = false;
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      const f = /^(\s*)(`{3,}|~{3,})(.*)$/.exec(line);
      if (f) {
        if (f[1]) frag.append(document.createTextNode(f[1]));
        frag.append(el('span', 'fmt-fence', f[2]));
        if (f[3]) frag.append(el('span', 'fmt-lang', f[3]));
        inFence = !inFence;
      } else if (inFence) {
        if (line) frag.append(el('span', 'fmt-block', line));
      } else {
        appendInlineFmt(frag, line);
      }
      if (i < lines.length - 1) frag.append(document.createTextNode('\n'));
    }
    if (val.endsWith('\n')) frag.append(document.createTextNode('\u200b'));
    inputBackdrop.replaceChildren(frag);
    syncBackdropScroll();
    syncCodeBtn();
  };
  const autosize = () => {
    input.style.height = 'auto';
    const next = Math.min(input.scrollHeight, innerHeight * 0.4) + 'px';
    if (next !== lastInputHeight) { lastInputHeight = next; }
    input.style.height = next;
    if (inputBackdrop) inputBackdrop.style.height = next;
    syncBackdrop();
  };
  input.addEventListener('scroll', syncBackdropScroll, { passive: true });
  input.addEventListener('keyup', syncCodeBtn);
  input.addEventListener('click', syncCodeBtn);
  // Enter steers a running task (or sends when idle); Ctrl/Cmd+Enter queues the message for after it.
  // The button stops a running task.
  let queueNext = false;
  $('form').addEventListener('submit', (e) => {
    e.preventDefault();
    const queue = queueNext;
    queueNext = false;
    const text = input.value.trim();
    if (!text && !attachments.length) return;
    input.value = '';
    autosize();
    if (text) rememberPrompt(text);
    const images = attachments.map(({ mediaType, data }) => ({ mediaType, data }));
    attachments = [];
    renderAttachments();
    vscode.postMessage({ type: 'send', tab: activeTab, text, queue, images });
    scroll(true);
  });

  // ---------- Images: paste or drop them into the input; they go with the next message ----------
  const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'];
  const MAX_IMAGES = 8, MAX_IMAGE_BYTES = 5 * 1024 * 1024;
  const attachList = $('attachments');
  let attachments = []; // { mediaType, data, name }
  let attachHint = null;
  function renderAttachments() {
    attachList.hidden = !attachments.length && !attachHint;
    const chips = attachments.map((a, i) => {
      const chip = el('div', 'attachment');
      const img = el('img');
      img.src = `data:${a.mediaType};base64,${a.data}`;
      img.alt = a.name;
      chip.title = a.name;
      chip.append(img, button('action remove', icon('close'), () => { attachments.splice(i, 1); renderAttachments(); input.focus(); }, `Remove ${a.name}`));
      return chip;
    });
    attachList.replaceChildren(...chips, ...(attachHint ? [el('span', 'attach-hint', attachHint)] : []));
  }
  function hint(text) {
    attachHint = text;
    renderAttachments();
    setTimeout(() => { if (attachHint === text) { attachHint = null; renderAttachments(); } }, 4000);
  }
  function attachFiles(files) {
    const targetTab = activeTab;
    for (const f of files) {
      if (!IMAGE_TYPES.includes(f.type)) { hint(`${f.name || 'This file'} is not a PNG, JPEG, GIF, or WebP image.`); continue; }
      if (attachments.length >= MAX_IMAGES) return hint(`At most ${MAX_IMAGES} images per message.`);
      if (f.size > MAX_IMAGE_BYTES) { hint(`${f.name || 'The image'} is larger than 5 MB.`); continue; }
      const r = new FileReader();
      r.onload = () => {
        const data = String(r.result).split(',')[1];
        if (!data) return;
        const item = { mediaType: f.type, data, name: f.name || 'Pasted image' };
        if (activeTab === targetTab) {
          if (attachments.length >= MAX_IMAGES) return;
          attachments.push(item);
          renderAttachments();
        } else if (targetTab) {
          const d = drafts.get(targetTab) ?? { text: '', attachments: [] };
          if (d.attachments.length >= MAX_IMAGES) return;
          d.attachments.push(item);
          drafts.set(targetTab, d);
        }
      };
      r.readAsDataURL(f);
    }
  }
  input.addEventListener('paste', (e) => {
    const files = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith('image/'));
    if (!files.length) return;
    e.preventDefault();
    attachFiles(files);
  });
  $('form').addEventListener('dragover', (e) => { if ([...(e.dataTransfer?.types ?? [])].includes('Files')) e.preventDefault(); });
  $('form').addEventListener('drop', (e) => {
    const files = [...(e.dataTransfer?.files ?? [])];
    if (!files.length) return;
    e.preventDefault();
    attachFiles(files);
  });
  // Stop while working; while sleeping it sends, and the message wakes the task.
  send.addEventListener('click', () => (state.busy && !state.sleeping ? vscode.postMessage({ type: 'cancel', tab: activeTab }) : $('form').requestSubmit()));
  // Refine: the host rewrites the prompt with the routed model; only the originating tab stays locked.
  const refiningTabs = new Set();
  function syncRefiningUi(tab = activeTab) {
    const on = Boolean(tab && refiningTabs.has(tab));
    input.readOnly = on;
    refineBtn.disabled = on;
    refineBtn.setAttribute('aria-busy', String(on));
    refineBtn.replaceChildren(on ? icon('loading', 'codicon-modifier-spin') : icon('sparkle'));
  }
  refineBtn.addEventListener('click', () => {
    if (!activeTab || refiningTabs.has(activeTab) || !input.value.trim()) return input.focus();
    refiningTabs.add(activeTab);
    syncRefiningUi(activeTab);
    vscode.postMessage({ type: 'refine', tab: activeTab, text: input.value });
  });
  function applyRefined(m) {
    const targetTab = m.tabId || activeTab;
    if (targetTab) refiningTabs.delete(targetTab);
    syncRefiningUi(activeTab);
    if (m.tabId && activeTab && m.tabId !== activeTab) {
      if (m.text) {
        const d = drafts.get(m.tabId) ?? { text: '', attachments: [] };
        d.text = m.text;
        drafts.set(m.tabId, d);
        saveDrafts();
      }
      return;
    }
    input.focus();
    if (!m.text) {
      refineBtn.title = `Refine failed: ${m.error || 'no answer'}`;
      refineBtn.classList.add('refine-failed');
      setTimeout(() => { refineBtn.classList.remove('refine-failed'); refineBtn.title = REFINE_TITLE; }, 4000);
      return;
    }
    // insertText keeps the change in the undo stack, so Ctrl+Z brings back the original prompt.
    input.select();
    if (!document.execCommand('insertText', false, m.text)) input.value = m.text;
    refineBtn.title = `${REFINE_TITLE} Last refined by ${m.model}.`;
    autosize();
  }
  const REFINE_TITLE = refineBtn.title;

  // ---------- Prompt history: Up and Down recall sent messages, like a shell ----------
  const MAX_PROMPTS = 100;
  let promptHistory = vscode.getState()?.prompts ?? [];
  let histIndex = -1, histDraft = '';
  function rememberPrompt(text) {
    if (promptHistory.at(-1) !== text) promptHistory = [...promptHistory, text].slice(-MAX_PROMPTS);
    vscode.setState({ ...(vscode.getState() || {}), prompts: promptHistory });
    histIndex = -1;
  }
  function recallPrompt(i) {
    histIndex = i;
    input.value = i < 0 ? histDraft : promptHistory.at(-1 - i);
    input.setSelectionRange(input.value.length, input.value.length);
    autosize();
  }
  input.addEventListener('keydown', (e) => {
    if (e.isComposing || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || slashOpen) return;
    const beforeCaret = input.value.slice(0, input.selectionStart);
    const afterCaret = input.value.slice(input.selectionEnd);
    if (e.key === 'ArrowUp' && !beforeCaret.includes('\n') && histIndex < promptHistory.length - 1) {
      e.preventDefault();
      if (histIndex < 0) histDraft = input.value;
      recallPrompt(histIndex + 1);
    } else if (e.key === 'ArrowDown' && histIndex >= 0 && !afterCaret.includes('\n')) {
      e.preventDefault();
      recallPrompt(histIndex - 1);
    }
  });
  // Typing after a recall starts a new draft, so Down no longer walks the history.
  input.addEventListener('input', () => { histIndex = -1; });
  // ---------- Slash menu: "/" at the start of the input lists skills ----------
  const slash = $('slash');
  const MAX_SLASH = 50;
  let skills = null, commands = [], agents = [], plugins = [], modes = [], mcpPrompts = [], mcpResources = [], slashItems = [], slashActive = 0, slashOpen = false;
  input.setAttribute('aria-autocomplete', 'list');
  input.setAttribute('aria-controls', 'slash');
  const slashQuery = () => /^\/([\w.:-]*)$/.exec(input.value.slice(0, input.selectionStart))?.[1];
  // "@" at a word start opens the file menu; the query is what follows it, up to the caret.
  const atMatch = () => /(^|\s)@([\w./:-]*)$/.exec(input.value.slice(0, input.selectionStart));
  // "#" at a word start opens the context menu (#9): problems, git changes, selection, terminal, codebase.
  const hashMatch = () => /(^|\s)#([\w:.-]*)$/.exec(input.value.slice(0, input.selectionStart));
  const HASH_ITEMS = [
    { name: 'problems', ic: 'warning', description: 'Errors and warnings in the Problems panel' },
    { name: 'changes', ic: 'git-compare', description: 'The uncommitted git changes (the diff)' },
    { name: 'selection', ic: 'selection', description: 'The text selected in the editor' },
    { name: 'terminal', ic: 'terminal', description: 'The last terminal command and its output' },
    { name: 'codebase', ic: 'search', description: 'Search the whole project before answering' },
  ];
  let menuKind = 'skill', fileItems = null, fileQuery = null;
  // Commands that act on the conversation itself (handled by the extension, not the agent).
  const SESSION_COMMANDS = [
    { name: 'clear', description: 'Start fresh: a new conversation in this chat. Use it when you switch tasks, to send fewer tokens', source: 'session' },
    { name: 'compact', description: 'Compress this conversation now, to save tokens', source: 'session' },
    { name: 'cost', description: 'Tokens and cost of this conversation', source: 'session' },
    { name: 'rewind', description: 'Go back to before a prompt and undo its edits', hint: '[n]', source: 'session' },
    { name: 'fork', description: 'Copy this conversation into a new one, whole or up to a prompt', hint: '[n]', source: 'session' },
    { name: 'checkpoints', description: 'The prompts of this conversation', source: 'session' },
    { name: 'export', description: 'Export this conversation as an HTML page; pick the turns', source: 'session' },
    { name: 'timeline', description: 'Workspace snapshots of this task: view the changes or restore one', source: 'session' },
    { name: 'restore', description: 'Put the workspace back to a timeline step (the current state is saved first)', hint: '<step>', source: 'session' },
    { name: 'approvals', description: 'Every tool and MCP server: set it to allow, ask, or deny', source: 'session' },
    { name: 'agents-active', description: 'The agents and subagents at work, with what each is doing', source: 'session' },
    { name: 'ports', description: 'Ports in use by what task-x started: open one in the browser or stop it', source: 'session' },
  ];
  function closeSlash() {
    slashOpen = false;
    fileQuery = null;
    slash.hidden = true;
    input.removeAttribute('aria-activedescendant');
    input.setAttribute('aria-expanded', 'false');
  }
  function acceptSlash(i = slashActive) {
    const s = slashItems[i];
    if (!s) return;
    if (menuKind === 'hash') {
      const m = hashMatch();
      const at = m ? input.selectionStart - m[2].length : input.selectionStart;
      const after = input.value.slice(input.selectionStart);
      input.value = input.value.slice(0, at) + s.name + ' ' + after;
      const end = at + s.name.length + 1;
      input.setSelectionRange(end, end);
      closeSlash();
      autosize();
      input.focus();
      return;
    }
    if (menuKind === 'file') {
      const m = atMatch();
      const at = m ? input.selectionStart - m[2].length : input.selectionStart;
      const after = input.value.slice(input.selectionStart);
      // A folder keeps the menu open to pick a file inside it, or the folder itself (first row).
      const browse = s.path.endsWith('/') && !s.self;
      const text = s.path + (browse ? '' : ' ');
      input.value = input.value.slice(0, at) + text + after;
      const end = at + text.length;
      input.setSelectionRange(end, end);
      if (browse) { slashActive = 0; renderSlash(); } else closeSlash();
      autosize();
      input.focus();
      return;
    }
    if (s.kind === 'action') { closeSlash(); input.value = ''; autosize(); return void vscode.postMessage({ type: 'slashAction', action: s.action }); }
    if (s.kind === 'plugin') return void vscode.postMessage({ type: 'slashAction', action: 'viewPlugin', key: s.id });
    if (s.kind === 'command') {
      // A command takes its arguments after the name; the hint shows what to type.
      const rest = input.value.slice(input.selectionStart).replace(/^\S*/, '').trimStart();
      input.value = `/${s.name} ${rest}`;
      const end = s.name.length + 2;
      input.setSelectionRange(end, end);
      closeSlash();
      autosize();
      input.focus();
      return;
    }
    if (s.kind === 'mcpPrompt') { closeSlash(); input.value = ''; autosize(); return void vscode.postMessage({ type: 'slashAction', action: 'mcpPrompt', key: s.key }); }
    if (s.kind === 'mode') { closeSlash(); input.value = ''; autosize(); return void vscode.postMessage({ type: 'slashAction', action: 'mode', key: s.mode }); }
    const rest = input.value.slice(input.selectionStart).replace(/^\S*/, '').trimStart();
    // `@agent` at the start runs the whole task as that agent; a skill is called by its slash command.
    const lead = s.kind === 'agent' ? `@${s.name} ` : `/${s.name} `;
    input.value = lead + rest;
    const end = lead.length;
    input.setSelectionRange(end, end);
    closeSlash();
    autosize();
    input.focus();
  }
  function markActive() {
    const opts = [...slash.querySelectorAll('.slash-item')];
    opts.forEach((c, i) => c.setAttribute('aria-selected', String(i === slashActive)));
    const a = opts[slashActive];
    if (a?.id) { input.setAttribute('aria-activedescendant', a.id); a.scrollIntoView({ block: 'nearest' }); }
  }
  function renderFiles(q, atStart) {
    menuKind = 'file';
    slash.setAttribute('aria-label', 'Agents, files, and folders');
    if (fileQuery !== q) { fileQuery = q; vscode.postMessage({ type: 'listFiles', query: q }); }
    const files = (fileItems || []).filter((p) => p !== q).map((p) => ({ path: p }));
    // At the start of the message, `@name` picks a custom agent for the whole task.
    const ql = q.toLowerCase();
    const agentItems = atStart && !q.includes('/') ? agents.filter((a) => a.name.toLowerCase().includes(ql)).slice(0, 8).map((a) => ({ path: a.name, agent: a })) : [];
    slashItems = [...agentItems, ...(q.endsWith('/') && fileItems ? [{ path: q, self: true }, ...files] : files)];
    slashActive = Math.min(slashActive, Math.max(0, slashItems.length - 1));
    slash.replaceChildren();
    if (!fileItems) slash.append(el('div', 'slash-empty', 'Loading files…'));
    else if (!slashItems.length) slash.append(el('div', 'slash-empty', `No file or folder matches "@${q}".`));
    slashItems.forEach((s, i) => {
      const o = el('div', 'slash-item file-item');
      o.id = `slash-${i}`;
      o.setAttribute('role', 'option');
      const dir = s.path.endsWith('/');
      const name = dir ? s.path.slice(0, -1).split('/').pop() + '/' : s.path.split('/').pop();
      const parent = s.path.slice(0, s.path.length - name.length).replace(/\/$/, '');
      const head = el('div', 'slash-head');
      if (s.agent) {
        head.append(icon('task-x'), el('span', 'slash-name', `@${s.agent.name}`), el('span', 'slash-params', s.agent.writes === false ? 'Agent · read-only' : 'Agent'));
        o.append(head);
        if (s.agent.description) o.append(el('div', 'slash-desc', s.agent.description));
        o.addEventListener('mousedown', (e) => { e.preventDefault(); acceptSlash(i); });
        o.addEventListener('mousemove', () => { if (slashActive !== i) { slashActive = i; markActive(); } });
        return void slash.append(o);
      }
      const isDocs = s.path.startsWith('docs:');
      head.append(icon(isDocs ? 'book' : s.self ? 'folder-opened' : dir ? 'folder' : 'file'), el('span', 'slash-name', isDocs ? s.path : name));
      if (isDocs) head.append(el('span', 'slash-params', 'Indexed docs'));
      if (s.self) head.append(el('span', 'slash-params', 'Add this folder'));
      else if (parent) head.append(el('span', 'slash-params', parent));
      o.append(head);
      o.addEventListener('mousedown', (e) => { e.preventDefault(); acceptSlash(i); });
      o.addEventListener('mousemove', () => { if (slashActive !== i) { slashActive = i; markActive(); } });
      slash.append(o);
    });
    slashOpen = true;
    slash.hidden = false;
    input.setAttribute('aria-expanded', 'true');
    markActive();
  }
  function renderHash(q) {
    menuKind = 'hash';
    slash.setAttribute('aria-label', 'Context');
    const ql = q.toLowerCase();
    // MCP resources (#15) come after the built-in items; they insert `#mcp:<server>:<uri>`.
    const res = mcpResources.filter((r) => !ql || r.name.toLowerCase().includes(ql)).slice(0, 30).map((r) => ({ name: r.token, label: r.name, ic: 'database', description: r.description }));
    slashItems = [...HASH_ITEMS.filter((h) => h.name.startsWith(ql)), ...res];
    slashActive = Math.min(slashActive, Math.max(0, slashItems.length - 1));
    slash.replaceChildren(el('div', 'slash-group', 'Add context'));
    if (!slashItems.length) return closeSlash();
    slashItems.forEach((s, i) => {
      const o = el('div', 'slash-item hash-item');
      o.id = `slash-${i}`;
      o.setAttribute('role', 'option');
      const head = el('div', 'slash-head');
      head.append(icon(s.ic, 'slash-icon'), el('span', 'slash-name', `#${s.label ?? s.name}`), el('span', 'slash-params', s.description));
      o.append(head);
      o.addEventListener('mousedown', (e) => { e.preventDefault(); acceptSlash(i); });
      o.addEventListener('mousemove', () => { if (slashActive !== i) { slashActive = i; markActive(); } });
      slash.append(o);
    });
    slashOpen = true;
    slash.hidden = false;
    input.setAttribute('aria-expanded', 'true');
    markActive();
  }
  function renderSlash() {
    const at = atMatch();
    if (at) return renderFiles(at[2], at.index === 0);
    const hash = hashMatch();
    if (hash) return renderHash(hash[2]);
    menuKind = 'skill';
    slash.setAttribute('aria-label', 'Skills, commands, agents, and plugins');
    const q = slashQuery();
    if (q === undefined) return closeSlash();
    const ql = q.toLowerCase();
    // Names that start with the query first, then names or descriptions that contain it.
    const match = (list, name) => {
      const starts = list.filter((s) => name(s).toLowerCase().startsWith(ql));
      const rest = ql ? list.filter((s) => !starts.includes(s) && (name(s).toLowerCase().includes(ql) || (s.description || '').toLowerCase().includes(ql))) : [];
      return [...starts, ...rest];
    };
    const ACTIONS = [
      { kind: 'action', action: 'newSkill', name: 'New skill…', description: 'Create .claude/skills/<name>/SKILL.md in this project.', ic: 'add' },
      { kind: 'action', action: 'newCommand', name: 'New command…', description: 'Create .claude/commands/<name>.md in this project. Use $ARGUMENTS for what follows /name.', ic: 'terminal' },
      { kind: 'action', action: 'newAgent', name: 'New agent…', description: 'Create .claude/agents/<name>.md in this project.', ic: 'person-add' },
      { kind: 'action', action: 'installPlugin', name: 'Install plugin…', description: 'From a marketplace (task-x or Claude Code), a git URL, owner/repo, or a folder. No Claude CLI needed.', ic: 'extensions' },
    ];
    const groups = [
      ['Commands', match([...SESSION_COMMANDS, ...commands].map((c) => ({ ...c, kind: 'command' })), (c) => c.name)],
      ['Skills', match((skills || []).map((s) => ({ ...s, kind: 'skill' })), (s) => s.name)],
      ['Agents', match(agents.map((a) => ({ ...a, kind: 'agent', description: [a.writes === false ? 'read-only' : '', a.model ? `model ${a.model}` : '', a.description].filter(Boolean).join(' · ') })), (a) => a.name)],
      ['MCP prompts', match(mcpPrompts.map((p) => ({ ...p, kind: 'mcpPrompt', ic: 'comment-discussion' })), (p) => p.name)],
      ['Modes', modes.length ? match([{ kind: 'mode', mode: '', name: 'Default mode', description: 'No custom mode instructions', ic: state.chatMode ? 'circle-large-outline' : 'pass-filled' }, ...modes.map((md) => ({ ...md, kind: 'mode', mode: md.name, ic: md.active ? 'pass-filled' : 'circle-large-outline' }))], (md) => md.name) : []],
      ['Plugins', match(plugins.map((p) => ({
        ...p, kind: 'plugin', name: p.id,
        description: [p.version ? `v${p.version}` : '', p.enabled ? 'enabled' : 'disabled', p.counts ? ['skills', 'agents', 'commands'].filter((k) => p.counts[k]).map((k) => `${p.counts[k]} ${k}`).join(', ') : '', p.description].filter(Boolean).join(' · '),
      })), (p) => p.id)],
      ['Add', match(ACTIONS, (a) => a.name)],
    ].map(([title, list]) => [title, list.slice(0, MAX_SLASH)]).filter(([, list]) => list.length);
    slashItems = groups.flatMap(([, list]) => list);
    slashActive = Math.min(slashActive, Math.max(0, slashItems.length - 1));
    slash.replaceChildren();
    if (!skills) slash.append(el('div', 'slash-empty', 'Loading skills, agents, and plugins…'));
    else if (!slashItems.length) slash.append(el('div', 'slash-empty', `Nothing matches "/${q}".`));
    const ICONS = { skill: 'symbol-event', command: 'terminal', agent: 'task-x', plugin: 'extensions', mode: 'circle-large-outline' };
    let i = 0;
    for (const [title, list] of groups) {
      slash.append(el('div', 'slash-group', title));
      for (const s of list) {
        const at = i++;
        const o = el('div', `slash-item ${s.kind}`);
        o.id = `slash-${at}`;
        o.setAttribute('role', 'option');
        const head = el('div', 'slash-head');
        head.append(icon(s.ic || ICONS[s.kind], 'slash-icon'), el('span', 'slash-name', s.kind === 'skill' || s.kind === 'command' ? `/${s.name}` : s.kind === 'agent' ? `@${s.name}` : s.name));
        if (s.params?.length) head.append(el('span', 'slash-params', s.params.map((p) => `${p}=`).join(' ')));
        if (s.hint) head.append(el('span', 'slash-params', s.hint));
        if (s.source) head.append(el('span', 'slash-src', s.source));
        const tools = el('span', 'slash-tools');
        const tool = (ic, title, fn) => {
          const b = button('slash-tool', icon(ic), fn, title);
          b.tabIndex = -1;
          b.addEventListener('mousedown', (e) => { e.preventDefault(); e.stopPropagation(); });
          tools.append(b);
        };
        if (s.view != null) tool('go-to-file', 'View', () => vscode.postMessage({ type: 'slashAction', action: 'view', key: s.view }));
        if (s.kind === 'plugin') {
          tool('book', 'View', () => vscode.postMessage({ type: 'slashAction', action: 'viewPlugin', key: s.id }));
          if (s.source === 'user' || s.source === 'workspace') tool('gear', 'Update or uninstall', () => vscode.postMessage({ type: 'slashAction', action: 'managePlugin', key: s.id }));
          tool(s.enabled ? 'circle-slash' : 'check', s.enabled ? 'Disable' : 'Enable', () => vscode.postMessage({ type: 'slashAction', action: 'togglePlugin', key: s.id, enable: !s.enabled }));
        }
        if (tools.childElementCount) head.append(tools);
        o.append(head);
        if (s.description) o.append(el('div', 'slash-desc', s.description));
        o.addEventListener('mousedown', (e) => { e.preventDefault(); acceptSlash(at); });
        o.addEventListener('mousemove', () => { if (slashActive !== at) { slashActive = at; markActive(); } });
        slash.append(o);
      }
    }
    if (!slashOpen || !skills) vscode.postMessage({ type: 'listSkills' });
    slashOpen = true;
    slash.hidden = false;
    input.setAttribute('aria-expanded', 'true');
    markActive();
  }
  input.addEventListener('input', () => { slashActive = 0; renderSlash(); });
  input.addEventListener('click', renderSlash);
  input.addEventListener('blur', () => setTimeout(closeSlash, 100));
  input.addEventListener('keydown', (e) => {
    if (!slashOpen || e.isComposing) return;
    const n = slashItems.length;
    if (e.key === 'ArrowDown' && n) { slashActive = (slashActive + 1) % n; markActive(); }
    else if (e.key === 'ArrowUp' && n) { slashActive = (slashActive - 1 + n) % n; markActive(); }
    else if ((e.key === 'Enter' && !e.shiftKey || e.key === 'Tab') && n) acceptSlash();
    else if (e.key === 'Escape') closeSlash();
    else return;
    e.preventDefault();
    e.stopImmediatePropagation();
  });

  // A code block in the prompt: typing ``` at a line start adds the closing fence and puts the caret inside.
  // Enter inside an open block adds a line (preserving indentation); Ctrl/Cmd+Enter still sends.
  input.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return;
    const before = input.value.slice(0, input.selectionStart);
    if (!(e.ctrlKey || e.metaKey) && fenceOpen(before)) {
      const curLine = before.slice(before.lastIndexOf('\n') + 1);
      const indent = /^[ \t]+/.exec(curLine)?.[0] || '';
      if (indent) {
        e.preventDefault();
        insert(`\n${indent}`, 1 + indent.length);
      }
      return;
    }
    e.preventDefault();
    queueNext = e.ctrlKey || e.metaKey;
    $('form').requestSubmit();
  });
  input.addEventListener('input', autosize);
  // Backticks: ` wraps the selection or adds a closing `; typing ` before a closing ` steps over it;
  // a third ` at a line start opens a ``` block with its closing fence. A selection of several
  // lines becomes a block. Edits go through insertText, so Ctrl+Z (Cmd+Z) undoes them.
  const insert = (text, caretFrom, caretTo = caretFrom) => {
    const start = input.selectionStart;
    if (!document.execCommand('insertText', false, text)) input.setRangeText(text, start, input.selectionEnd, 'end');
    input.setSelectionRange(start + caretFrom, start + caretTo);
    autosize();
  };
  const wrapWithBackticks = () => {
    input.focus();
    const { value: v, selectionStart: s, selectionEnd: t } = input;
    const sel = v.slice(s, t);
    const lineHead = v.slice(v.lastIndexOf('\n', s - 1) + 1, s);
    if (sel) {
      if (sel.includes('\n')) return insert(`${lineHead ? '\n' : ''}${FENCE}\n${sel.replace(/\n$/, '')}\n${FENCE}\n`, (lineHead ? 1 : 0) + FENCE.length);
      return insert(`\`${sel}\``, 1, 1 + sel.length);
    }
    if (!lineHead.trim()) return insert(`${FENCE}\n\n${FENCE}`, FENCE.length + 1);
    return insert('``', 1);
  };
  codeBtn?.addEventListener('click', wrapWithBackticks);
  input.addEventListener('keydown', (e) => {
    if (e.isComposing) return;
    // Ctrl/Cmd+E wraps selection in backticks or inserts a code block.
    if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'e') {
      e.preventDefault();
      return wrapWithBackticks();
    }
    // Tab inside a fenced code block inserts two spaces instead of leaving the input.
    if (e.key === 'Tab' && !e.ctrlKey && !e.metaKey && !e.altKey && !slashOpen && fenceOpen(input.value.slice(0, input.selectionStart))) {
      e.preventDefault();
      return insert('  ', 2);
    }
    // Backspace between empty paired backticks `` removes both cleanly.
    if (e.key === 'Backspace' && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const { value: v, selectionStart: s, selectionEnd: t } = input;
      if (s === t && s > 0 && v[s - 1] === '`' && v[s] === '`') {
        e.preventDefault();
        input.setSelectionRange(s - 1, s + 1);
        return insert('', 0);
      }
      return;
    }
    if (e.key !== '`' || e.ctrlKey || e.metaKey || e.altKey) return;
    const { value: v, selectionStart: s, selectionEnd: t } = input;
    const sel = v.slice(s, t);
    const lineHead = v.slice(v.lastIndexOf('\n', s - 1) + 1, s);
    e.preventDefault();
    if (sel) {
      if (sel.includes('\n')) return insert(`${lineHead ? '\n' : ''}${FENCE}\n${sel.replace(/\n$/, '')}\n${FENCE}\n`, (lineHead ? 1 : 0) + FENCE.length);
      return insert(`\`${sel}\``, 1, 1 + sel.length);
    }
    // The third backtick at a line start: a code block, with the caret on its empty line.
    if (lineHead === '``' && !fenceOpen(v.slice(0, s - 2))) {
      input.setSelectionRange(s - 2, v[s] === '`' ? s + 1 : s);
      return insert(`${FENCE}\n\n${FENCE}`, FENCE.length + 1);
    }
    // Inside a code block, or after a word character, a backtick is just a backtick.
    if (fenceOpen(v.slice(0, s)) || /\w$/.test(lineHead)) return insert('`', 1);
    if (v[s] === '`') return input.setSelectionRange(s + 1, s + 1);
    insert('``', 1);
  });

  // ---------- Long chats: hide earlier turns, click to load more or compact & clear ----------
  const PAGE_ITEMS = 80;
  const MAX_VISIBLE_ITEMS = 120;
  const MIN_VISIBLE_TURNS = 2;
  const olderBar = el('div', 'load-older');
  const olderLabel = el('span', 'older-label', 'Load more chat');
  const olderBtn = button('older-btn load', [icon('history'), olderLabel], () => drawOlder(), 'Load earlier chat messages');
  const compactBtn = button('older-btn compact', [icon('fold'), el('span', null, 'Compact & clear')], () => {
    compactBtn.disabled = true;
    vscode.postMessage({ type: 'compactChat' });
  }, 'Compact the conversation and remove earlier messages from the chat view');
  olderBar.append(olderBtn, compactBtn);
  /** Where the last page of `items` starts: a turn's first row within twice PAGE_ITEMS rows, else mid-turn. */
  function pageStart(items) {
    if (items.length <= PAGE_ITEMS) return 0;
    const floor = items.length - PAGE_ITEMS;
    for (let i = floor; i >= Math.max(0, items.length - 2 * PAGE_ITEMS); i--) if (items[i].kind === 'user') return i;
    return floor;
  }
  /** Shows the Load more / Compact bar at the top while earlier rows are hidden. */
  function showOlderBar() {
    if (!older.length) return void olderBar.remove();
    compactBtn.disabled = false;
    const turns = older.filter((it) => it.kind === 'user').length;
    olderLabel.textContent = `Load more chat (${turns ? `${turns} earlier turn${turns > 1 ? 's' : ''}` : `${older.length} earlier rows`})`;
    if (log.firstChild !== olderBar) log.prepend(olderBar);
  }
  /** Hides oldest rendered turns into `older` once a live chat grows past MAX_VISIBLE_ITEMS. */
  function trimOlder() {
    if (!stick || drawingOlder || replaying || visibleTurns.length <= MIN_VISIBLE_TURNS) return;
    let count = visibleTurns.reduce((n, t) => n + t.items.length, 0);
    if (count <= MAX_VISIBLE_ITEMS) return;
    let removed = false;
    while (visibleTurns.length > MIN_VISIBLE_TURNS && count > MAX_VISIBLE_ITEMS) {
      const old = visibleTurns.shift();
      old.el.remove();
      older.push(...old.items);
      count -= old.items.length;
      removed = true;
    }
    if (removed) {
      showOlderBar();
      scroll(true);
    }
  }
  /** Draws the next page of earlier rows above the ones on screen when clicked, keeping the view anchored. */
  function drawOlder() {
    if (!older.length) return;
    const start = pageStart(older);
    const page = older.slice(start);
    older = older.slice(0, start);
    const saved = { turn, current, turnFiles };
    const frag = document.createDocumentFragment();
    turn = null; current = null; turnFiles = null;
    drawnTurns = [];
    sink = frag; replaying = true; drawingOlder = true;
    try {
      page.forEach(renderItem);
    } finally {
      const added = drawnTurns;
      drawnTurns = null;
      sink = log; replaying = false; drawingOlder = false;
      ({ turn, current, turnFiles } = saved);
      if (added.length) visibleTurns.unshift(...added);
    }
    const height = log.scrollHeight, top = log.scrollTop;
    olderBar.after(frag);
    log.scrollTop = top + (log.scrollHeight - height);
    showOlderBar();
  }

  // ---------- Messages from the extension ----------
  const TAB_SCOPED = new Set([
    'jobs', 'history', 'item', 'delta', 'toolDone', 'svgImage', 'approval', 'approvalDone',
    'questions', 'questionsDone', 'laneUpdate', 'usage', 'tokens', 'contextUsage',
    'clearDraft', 'setInput', 'restorable',
  ]);
  window.addEventListener('message', ({ data: m }) => {
    if (m.tabId && activeTab && m.tabId !== activeTab && TAB_SCOPED.has(m.type)) return;
    switch (m.type) {
      case 'history': {
        log.replaceChildren();
        turn = null; current = null; turnFiles = null;
        visibleTurns = [];
        tokLiveChars = 0;
        tokShown = { input: 0, output: 0, cached: 0, total: 0 };
        lanes.clear();
        // Every subtask counts on the board, also those of turns not drawn yet.
        for (const it of m.items) if (it.kind === 'lane') lanes.set(it.taskId, it);
        const start = pageStart(m.items);
        older = m.items.slice(0, start);
        const frag = document.createDocumentFragment();
        sink = frag; replaying = true;
        try {
          m.items.slice(start).forEach(renderItem);
        } finally {
          sink = log; replaying = false;
        }
        log.append(frag);
        renderBoard();
        // A tab drawn while its answer streams keeps the last message open for the text still to come.
        if (!m.streaming) current = null;
        welcome();
        showOlderBar();
        const savedScroll = activeTab ? tabScrolls.get(activeTab) : undefined;
        if (savedScroll && !savedScroll.stick) {
          stick = false;
          log.scrollTo({ top: savedScroll.top, behavior: 'instant' });
        } else {
          scroll(true);
        }
        break;
      }
      case 'status':
        state = { ...state, mode: m.mode, showModes: m.showModes, maxParallel: m.maxParallel, busy: m.busy, sleeping: m.sleeping ?? null, chrome: m.chrome ?? state.chrome, editMode: m.editMode ?? state.editMode, autoCommit: m.autoCommit ?? state.autoCommit, night: m.night ?? state.night, nightPlanner: m.nightPlanner ?? state.nightPlanner, nightWorker: m.nightWorker ?? state.nightWorker, refineModel: 'refineModel' in m ? m.refineModel : state.refineModel, helperModel: 'helperModel' in m ? m.helperModel : state.helperModel, agent: 'agent' in m ? m.agent : state.agent, effort: 'effort' in m ? m.effort : state.effort, sandbox: m.sandbox ?? state.sandbox, allowOutsideEdit: m.allowOutsideEdit ?? state.allowOutsideEdit, ownsWorkspace: m.ownsWorkspace ?? state.ownsWorkspace, outsideEditWanted: m.outsideEditWanted ?? state.outsideEditWanted, chatMode: 'chatMode' in m ? m.chatMode : state.chatMode, cliEngines: Array.isArray(m.cliEngines) ? m.cliEngines : state.cliEngines };
        if ('workspaceName' in m) {
          const fc = $('folderChip');
          const name = String(m.workspaceName || '').trim();
          state.workspaceName = name;
          if (fc) {
            fc.hidden = !name;
            if (name) {
              fc.replaceChildren(icon('folder'), el('span', 'folder-chip-name', name));
              fc.title = `Workspace: ${name}`;
            }
          }
          updateWelcome();
        }
        renderToolbar();
        fillSettings();
        fillAgents();
        break;
      case 'models':
        state.modelGroups = m.groups;
        state.active = m.active;
        renderToolbar();
        fillModels();
        break;
      case 'changes': renderChanges(m.files); break;
      case 'item': renderItem(m.item); trimOlder(); scroll(); break;
      // A delta with no reply on screen (a row came in between) starts one, so no text is lost.
      case 'delta': if (!current) renderItem({ kind: 'assistant', text: '' }); current.text += m.text; if (current.item) current.item.text = current.text; liveTokens(m.text); scheduleRender(); break;
      case 'toolDone': {
        for (let i = visibleTurns.length - 1; i >= 0; i--) {
          const it = visibleTurns[i].items.find((x) => x.kind === 'tool' && x.id === m.id);
          if (it) {
            Object.assign(it, { ok: m.ok, jobState: m.jobState, output: m.output, outputCut: m.outputCut, tokens: m.tokens, svg: m.svg, image: m.image, ...(m.browser ? { browser: m.browser } : {}) });
            break;
          }
        }
        const row = log.querySelector(`.row.tool[data-id="${CSS.escape(m.id)}"]`);
        if (row) {
          row.dataset.state = m.ok ? 'ok' : 'fail';
          row.querySelector('.tool-stop')?.remove();
          row.classList.toggle('quiet', Boolean(row.dataset.edit) && m.ok);
          const labEl = row.querySelector('.label');
          if (labEl) {
            const rawTool = labEl.dataset.tool || '';
            const [owner, full] = rawTool.includes(' › ') ? rawTool.split(' › ') : [null, rawTool];
            const cleanTool = full.replace(/^mcp__task-x__/, '');
            const plain = TOOL_LABELS[cleanTool] || cleanTool.replace(/^mcp__([^_]+)__/, '$1: ');
            labEl.textContent = ({ outdated: 'Outdated · ', timedOut: 'Timed out · ', cancelled: 'Stopped · ' }[m.jobState] || '') + (owner ? owner + ' › ' : '') + toolStateLabel(cleanTool, plain, m.ok ? 'ok' : 'fail');
          }
          if (m.browser && !row.querySelector('.browser-where')) row.querySelector('.label')?.after(browserChip(m.browser));
          attachOutput(row, m.id, row.querySelector('.label')?.dataset.tool || '', m.ok, m.output, m.outputCut);
          tokenChip(row, m.tokens);
          if (m.svg && m.ok) svgPreview(row, m.id, m.svg);
          else if (m.image && m.ok) {
            const term = row.nextElementSibling?.classList.contains('term') ? row.nextElementSibling : null;
            (term || row).after(imageCard(m.image));
          }
          scroll();
        }
        break;
      }
      case 'imageLoaded': {
        if (m.dataUrl && m.src) imageCache.set(m.src, m.dataUrl);
        const selector = m.src ? `.img-preview[data-src="${CSS.escape(m.src)}"]` : `.img-preview[data-id="${CSS.escape(m.id)}"]`;
        for (const box of log.querySelectorAll(selector)) {
          box.classList.remove('loading');
          const status = box.querySelector('.img-status');
          if (m.dataUrl) {
            box.querySelector('img').src = m.dataUrl;
            status?.remove();
          } else {
            box.classList.add('failed');
            if (status) status.textContent = m.error ? `Image unavailable: ${m.error}` : 'Image unavailable';
          }
        }
        scroll();
        break;
      }
      case 'svgImage': {
        const box = log.querySelector(`.svg-preview[data-id="${CSS.escape(m.id)}"]`);
        if (!box) break;
        box.classList.remove('loading');
        const status = box.querySelector('.svg-status');
        if (m.data) {
          box.querySelector('img').src = `data:image/png;base64,${m.data}`;
          status?.remove();
        } else {
          box.classList.add('failed');
          if (status) status.textContent = m.error ? `No preview: ${m.error}` : 'No preview';
        }
        box.querySelector('.svg-warn')?.remove();
        if (m.warnings?.length) {
          const warn = el('span', 'svg-warn');
          warn.append(icon('warning'), el('span', null, `${m.warnings.length} warning${m.warnings.length > 1 ? 's' : ''}`));
          warn.title = m.warnings.join('\n');
          box.querySelector('.svg-name')?.after(warn);
        }
        break;
      }
      case 'approval': renderApproval(m); break;
      case 'refined': applyRefined(m); break;
      case 'questions': renderQuestions(m); break;
      case 'questionsDone':
        log.querySelector(`.questions[data-call-id="${CSS.escape(m.callId)}"]`)?.remove();
        break;
      // From the Agents view: scroll to a subtask's card.
      case 'jumpLane':
        if (typeof m.taskId === 'string') jumpToLane(m.taskId);
        break;
      case 'laneUpdate': {
        lanes.set(m.item.taskId, m.item);
        renderBoard();
        const old = log.querySelector(`.lane[data-task-id="${CSS.escape(m.item.taskId)}"]`);
        if (old) {
          const open = old.querySelector('details')?.open;
          const next = laneCard(m.item, old.querySelectorAll('.lane-step:not(.muted)').length - ((m.item.hidden || 0) - (Number(old.dataset.hidden) || 0)));
          if (open !== undefined && next.querySelector('details') && m.item.status === 'running') next.querySelector('details').open = open;
          next.classList.add('settled');
          old.replaceWith(next);
          scroll();
        }
        break;
      }
      case 'jobs': renderJobs(m.jobs); break;
      case 'todos':
        renderTodos(m.todos);
        break;
      case 'setInput':
        // An MCP prompt's text, to read and edit before sending.
        input.value = String(m.text ?? '').slice(0, 100_000);
        autosize();
        input.focus();
        break;
      case 'tools':
        toolList = m.tools;
        renderToolsChip();
        fillTools();
        break;
      case 'restorable': {
        for (let i = visibleTurns.length - 1; i >= 0; i--) {
          const it = visibleTurns[i].items.find((x) => x.kind === 'user' && x.id === m.id);
          if (it) { it.operations = it.operations?.length ? it.operations : [1]; break; }
        }
        const b = log.querySelector(`.request[data-id="${CSS.escape(m.id)}"] .restore-msg`);
        if (b) b.hidden = false;
        break;
      }
      case 'mcp':
        mcpServers = m.servers;
        renderMcpChip();
        fillMcp();
        break;
      case 'skills':
        skills = m.skills;
        commands = m.commands || [];
        agents = m.agents || [];
        plugins = m.plugins || [];
        modes = m.modes || [];
        mcpPrompts = m.mcpPrompts || [];
        mcpResources = m.mcpResources || [];
        if (slashOpen) renderSlash();
        fillCaps();
        fillAgents();
        break;
      case 'files':
        if (m.query === fileQuery) { fileItems = m.items; if (slashOpen && menuKind === 'file') renderFiles(m.query); }
        break;
      case 'editor': renderContext(m); break;
      case 'index': state.index = m.index; renderIndex(); updateWelcome(); break;
      case 'activityCount': renderActivity(m.agents, m.terminals); break;
      case 'contextUsage': renderMeter(m.used, m.window); break;
      case 'tokens': renderTokens(m); break;
      // A new chat: no images or text left from the last one.
      case 'clearDraft': attachments = []; renderAttachments(); input.value = ''; autosize(); break;
      case 'usage': {
        // The running total for the task, from the runtime: input and output tokens, never a price.
        const cached = m.cached ? ` (${fmtCount(m.cached)} cached)` : '';
        const note = el('div', 'usage-note', `↑${fmtCount(m.input)}${cached} ↓${fmtCount(m.output)} tokens`);
        if (m.cached) note.title = `${Math.min(100, Math.round((m.cached / Math.max(1, m.input)) * 100))}% of the prompt came from the provider's prompt cache, which costs less.`;
        response().append(note);
        scroll();
        break;
      }
      case 'queue': renderQueue(m.items, m.steering); break;
      case 'tasks': renderTasks(m); break;
      case 'tabs':
        swapDraft(activeTab, m.active);
        // Closed tabs take their drafts, scroll positions, and refining state with them.
        for (const id of [...drafts.keys()]) if (!m.tabs.some((t) => t.id === id)) drafts.delete(id);
        for (const id of [...tabScrolls.keys()]) if (!m.tabs.some((t) => t.id === id)) tabScrolls.delete(id);
        for (const id of [...refiningTabs]) if (!m.tabs.some((t) => t.id === id)) refiningTabs.delete(id);
        tabs = m.tabs;
        activeTab = m.active;
        renderTabs();
        break;
      case 'view': showView(m.view); break;
      case 'copySelection': {
        const text = getSelection()?.toString();
        if (text) copyText(text);
        break;
      }
      case 'approvalDone': {
        const card = log.querySelector(`.approval[data-call-id="${CSS.escape(m.callId)}"]`);
        if (card) {
          const label = { allow: 'Allowed', allowSession: 'Allowed for this session', always: 'Always allowed', deny: 'Denied' }[m.decision] || m.decision;
          card.querySelector('.actions').replaceChildren(icon(m.decision === 'deny' ? 'circle-slash' : 'check'), el('span', null, label));
          card.classList.add('resolved');
        }
        break;
      }
    }
  });

  renderToolbar();
  showView('chat');
  vscode.postMessage({ type: 'ready' });
  input.focus();
})();
