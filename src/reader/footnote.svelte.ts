/**
 * Сноски во всплывающем окне: ссылка на сноску (EPUB 3 noteref, сноски FB2, MOBI и EPUB 2 — по виду
 * ссылки) показывает текст сноски рядом, а не уводит к нему. Настройка footnotes: 'jump' — обычный
 * переход (кроме сносок, которые читалка прячет: aside epub:type="footnote" — их иначе не увидеть).
 */
import type { View } from '../../vendor/foliate-js/view.js';
import type { Rect } from './highlights';
import { sanitizeNote } from './sanitize';

const OPS_NS = 'http://www.idpf.org/2007/ops';
const REF_TYPES = /(^|\s)(noteref|biblioref|glossref)(\s|$)/;
const BACKLINK = /(^|\s)(doc-)?backlink(\s|$)/;
const NOTE_TYPES = /(^|\s)(footnotes?|endnotes?|note|rearnotes?)(\s|$)/;
const NOTE_ROLES = /(^|\s)doc-(footnote|endnote|rearnote|endnotes)(\s|$)/;
/** Подпись ссылки похожа на номер сноски: «1», «[12]», «*», «†», «а)». */
const MARKER = /^[\s[(]*(\d{1,4}|[*†‡§¶#]{1,3}|[a-zа-яё])[\s\])]*$/i;
/** Сноска не длиннее этого; длиннее — глава или раздел, по ссылке — переход. */
const MAX_NOTE_CHARS = 4000;
/** Заголовок сноски («1», «[2]») не длиннее этого — его в окне не показываем. */
const MAX_LABEL_CHARS = 12;
const BLOCK = 'p, li, dd, dt, div, td, blockquote, section, aside';

const epubType = (el: Element) => el.getAttributeNS(OPS_NS, 'type') ?? el.getAttribute('epub:type') ?? '';
const role = (el: Element) => el.getAttribute('role') ?? '';

/** Ссылка — на сноску ('yes'), может быть на сноску ('maybe': надстрочная, «[1]») или нет. */
export function refKind(a: Element): 'yes' | 'maybe' | 'no' {
  if (REF_TYPES.test(epubType(a)) || role(a).includes('doc-noteref')) return 'yes';
  if (BACKLINK.test(epubType(a)) || BACKLINK.test(role(a))) return 'no';
  const align = a.ownerDocument.defaultView?.getComputedStyle(a).verticalAlign ?? '';
  const raised = !!a.closest('sup, sub') || !!a.querySelector('sup, sub') || align === 'super' || align === 'sub';
  return raised || MARKER.test(a.textContent ?? '') ? 'maybe' : 'no';
}

/** Элемент — сноска по разметке (или внутри неё). */
function typedNote(el: Element): Element | null {
  for (let node: Element | null = el; node && node.localName !== 'body'; node = node.parentElement) {
    if (NOTE_TYPES.test(epubType(node)) || NOTE_ROLES.test(role(node))) return node;
  }
  return null;
}

/** Сноска, которую читалка прячет (aside epub:type="footnote" в тексте главы). */
function hiddenNote(el: Element | null): boolean {
  return !!el && el.localName === 'aside' && NOTE_TYPES.test(epubType(el));
}

/** Текст сноски: сама цель ссылки или блок вокруг неё (якорь без текста, строчный элемент). */
function noteBlock(target: Element): Element {
  const typed = typedNote(target);
  // Список сносок целиком (epub:type="footnotes" у раздела) — не сноска: берём блок цели.
  if (typed && !/(^|\s)(footnotes|endnotes|rearnotes)(\s|$)/.test(epubType(typed)) && !role(typed).includes('doc-endnotes')) {
    return typed;
  }
  const text = target.textContent?.trim() ?? '';
  const inline = !target.matches(BLOCK);
  return (!text || inline ? target.closest(BLOCK) : null) ?? target;
}

/** Копия сноски без короткого заголовка-номера («1», «[2]»). */
function withoutLabel(block: Element): Element {
  const copy = block.cloneNode(true) as Element;
  const first = copy.firstElementChild;
  if (first && (/^h[1-6]$/.test(first.localName) || first.matches('.title, header'))) {
    if ((first.textContent?.trim().length ?? 0) <= MAX_LABEL_CHARS) first.remove();
  }
  return copy;
}

/** Ссылка в документе книги — в координатах окна. */
export function elementRect(el: Element): Rect | null {
  const win = el.ownerDocument.defaultView;
  const frame = win?.frameElement?.getBoundingClientRect();
  if (!win || !frame) return null;
  const sx = win.innerWidth ? frame.width / win.innerWidth : 1;
  const sy = win.innerHeight ? frame.height / win.innerHeight : 1;
  const r = el.getBoundingClientRect();
  return { left: frame.left + r.left * sx, right: frame.left + r.right * sx, top: frame.top + r.top * sy, bottom: frame.top + r.bottom * sy };
}

/** Найденная сноска: HTML для окна и раздел книги (по нему разбираются ссылки внутри сноски). */
interface Found {
  html: string;
  section: number;
}

/**
 * Текст по ссылке, если это сноска. strict — подпись ссылки не говорит, что это сноска
 * ('maybe'): тогда цель должна быть сноской по разметке, вне основного текста или короткой.
 */
async function findNote(view: View, href: string, kind: 'yes' | 'maybe' | 'inner', onlyHidden: boolean): Promise<Found | null> {
  const book = view.book;
  const resolved = (await book.resolveHref?.(href)) as { index: number; anchor?: (doc: Document) => unknown } | null;
  if (!resolved || !Number.isInteger(resolved.index)) return null;
  const section = book.sections[resolved.index];
  if (!section) return null;
  const loaded = view.renderer.getContents().find((c) => c.index === resolved.index)?.doc;
  const doc = loaded ?? ((await section.createDocument?.()) as Document | undefined);
  if (!doc) return null;
  const anchor = resolved.anchor?.(doc);
  const target = anchor instanceof Element ? anchor : null;
  if (!target || target.localName === 'body') return null;
  const block = noteBlock(target);
  if (onlyHidden && !hiddenNote(block)) return null;
  const length = block.textContent?.trim().length ?? 0;
  if (length === 0 || length > MAX_NOTE_CHARS) return null;
  const typed = typedNote(block) !== null;
  if (kind === 'maybe' && !typed && section.linear !== 'no' && length > MAX_NOTE_CHARS / 4) return null;
  // Ссылка внутри сноски — другая сноска, только если цель — сноска по разметке или вне основного
  // текста; обратная ссылка («1» в начале сноски) ведёт в текст главы — это переход.
  if (kind === 'inner' && !typed && section.linear !== 'no') return null;
  const html = sanitizeNote(withoutLabel(block));
  return html.trim() ? { html, section: resolved.index } : null;
}

export class Footnote {
  /** Где ссылка, в координатах окна; null — окно закрыто. */
  anchor = $state<Rect | null>(null);
  html = $state('');
  /** Адрес сноски в книге — «Перейти к сноске в тексте». */
  href = $state<string | null>(null);
  #section = -1;
  #generation = 0;

  get open(): boolean {
    return this.anchor !== null;
  }

  close(): void {
    this.#generation++;
    this.anchor = null;
    this.html = '';
    this.href = null;
  }

  /**
   * Ссылка из текста книги (событие link foliate-js, его действие уже отменено): сноска — в окне,
   * иначе `go(href)` — обычный переход.
   */
  async fromLink(view: View, a: Element, href: string, mode: 'popup' | 'jump', go: (href: string) => void): Promise<void> {
    const kind = refKind(a);
    const generation = ++this.#generation;
    let found: Found | null = null;
    try {
      found = await findNote(view, href, kind === 'no' ? 'maybe' : kind, mode === 'jump' || kind === 'no');
    } catch (err) {
      console.error('footnote', err);
    }
    if (generation !== this.#generation) return;
    if (!found) {
      this.close();
      go(href);
      return;
    }
    this.#show(found, href, elementRect(a));
  }

  /** Перехватывать ли ссылку: в окне показываются сноски (и в режиме перехода — спрятанные). */
  wants(a: Element, mode: 'popup' | 'jump'): boolean {
    const kind = refKind(a);
    return mode === 'popup' ? kind !== 'no' : kind === 'yes';
  }

  /** Ссылка внутри окна сноски: другая сноска — в том же окне, иначе — переход. */
  async fromInner(view: View, raw: string, go: (href: string) => void, external: (href: string) => void): Promise<void> {
    const section = view.book.sections[this.#section];
    const href = section?.resolveHref?.(raw) ?? raw;
    if (view.book.isExternal?.(href)) {
      external(raw);
      return;
    }
    const generation = ++this.#generation;
    let found: Found | null = null;
    try {
      found = await findNote(view, href, 'inner', false);
    } catch (err) {
      console.error('footnote', err);
    }
    if (generation !== this.#generation) return;
    if (found) this.#show(found, href, this.anchor);
    else {
      this.close();
      go(href);
    }
  }

  #show(found: Found, href: string, anchor: Rect | null): void {
    this.html = found.html;
    this.href = href;
    this.#section = found.section;
    this.anchor = anchor ?? { left: innerWidth / 2, right: innerWidth / 2, top: innerHeight / 3, bottom: innerHeight / 3 };
  }
}
