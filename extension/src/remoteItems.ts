const TAB_EVENTS = new Set(['delta', 'item', 'toolDone', 'laneUpdate', 'history', 'approval', 'approvalDone', 'questions', 'questionsDone']);
const WINDOW_EVENTS = new Set(['status', 'tabs', 'models', 'skills', 'changes', 'remoteData']);
const LOCAL_ONLY = new Set(['output', 'outputCut', 'diff', 'diffCut', 'stop']);

type Msg = Record<string, unknown>;

/** A chat item as the phone needs it: no bulky fields (it asks for outputs and diffs), and an id it can match updates by. */
export function remoteItem(item: object): Msg {
  const out = Object.fromEntries(Object.entries(item).filter(([k]) => !LOCAL_ONLY.has(k)));
  return out.kind === 'lane' ? { ...out, id: out.taskId } : out;
}

/** The chat tab each phone shows. Phones that leave do not say so; only the newest `online` ones count. */
export class RemoteViewers {
  private readonly tabs = new Map<string, string>();

  show(mobileId: string, tabId: string): void {
    this.tabs.delete(mobileId);
    this.tabs.set(mobileId, tabId);
  }

  trim(online: number): void {
    for (const id of [...this.tabs.keys()].slice(0, Math.max(0, this.tabs.size - online))) this.tabs.delete(id);
  }

  of(tabId: string): string[] {
    return [...this.tabs].filter(([, t]) => t === tabId).map(([id]) => id);
  }

  /** The tab on every phone, when they all show the same one. */
  get only(): string | undefined {
    const shown = new Set(this.tabs.values());
    return shown.size === 1 ? [...shown][0] : undefined;
  }
}

/** Turns a webview message into the event the phone understands; undefined when the phone does not need it. */
export function remoteEvent(msg: Msg, viewers: RemoteViewers, findTool: (tabId: string, id: string) => object | undefined): Msg | undefined {
  const type = String(msg.type ?? '');
  if (WINDOW_EVENTS.has(type)) return msg;
  const tabId = typeof msg.tabId === 'string' ? msg.tabId : '';
  if (!TAB_EVENTS.has(type) || !viewers.of(tabId).length) return undefined;
  switch (type) {
    case 'item':
      return { ...msg, item: remoteItem(msg.item as object) };
    case 'laneUpdate':
      return { type: 'itemUpdate', tabId, item: remoteItem(msg.item as object) };
    case 'toolDone': {
      const item = findTool(tabId, String(msg.id ?? ''));
      return item && { type: 'itemUpdate', tabId, item: remoteItem(item) };
    }
    default:
      return msg;
  }
}
