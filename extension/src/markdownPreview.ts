import { constants } from 'node:fs';
import { open, realpath } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const limit = 256 * 1024;

export function markdownPath(root: string, target: string): string {
  if (target.length > 4096 || !target) throw new Error('Invalid link');
  const raw = target.split(/[?#]/, 1)[0];
  const name = raw.startsWith('file:///') ? fileURLToPath(raw) : decodeURIComponent(raw);
  const rel = path.relative(root, path.resolve(root, name));
  if (
    !/\.(md|markdown)$/i.test(name) ||
    /[:\\\x00-\x1f]/.test(name) ||
    name.startsWith('//') ||
    name.split('/').includes('..') ||
    rel.split(path.sep).some((s) => !s || s.startsWith('.') || s === 'node_modules')
  ) {
    throw new Error('Invalid workspace document');
  }
  return rel;
}

export async function readMarkdown(root: string, rel: string): Promise<string> {
  const file = path.join(await realpath(root), markdownPath(root, encodeURIComponent(rel)));
  if ((await realpath(file)) !== file) throw new Error('Linked document');
  const handle = await open(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const info = await handle.stat();
    if (!info.isFile() || info.size > limit || info.nlink !== 1 || (await realpath(file)) !== file) throw new Error('Unsupported document');
    const data = Buffer.alloc(limit + 1);
    let n = 0;
    while (n <= limit) {
      const { bytesRead } = await handle.read(data, n, data.length - n, n);
      if (!bytesRead) break;
      n += bytesRead;
    }
    if (n > limit || data.subarray(0, n).includes(0)) throw new Error('Unsupported document');
    return new TextDecoder('utf-8', { fatal: true }).decode(data.subarray(0, n));
  } finally {
    await handle.close();
  }
}

export function mentionsMarkdown(root: string, rel: string, items: readonly { kind: string; path?: string; text?: string }[]): boolean {
  const matches = (value: string) => {
    try {
      return markdownPath(root, value) === rel;
    } catch {
      return false;
    }
  };
  return items.some((item) => {
    if (item.kind === 'file' && item.path) return matches(item.path);
    if (item.kind !== 'assistant' || !item.text) return false;
    const pattern = /\]\(<?([^)<>\n]+)>?\)|`([^`\n]+)`|(?:^|\s)([^\s`<>()[\]]+?\.(?:md|markdown))(?=[.,:;!?\s]|$)/gi;
    for (const match of item.text.matchAll(pattern)) {
      if (matches(match[1] || match[2] || match[3])) return true;
    }
    return false;
  });
}
