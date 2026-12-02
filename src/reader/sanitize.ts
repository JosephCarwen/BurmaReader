/**
 * HTML статей словарей → безопасный HTML. Статьи — из чужих файлов (StarDict с HTML, разметка DSL
 * от ядра): остаются только теги оформления, классы оформления статей, цвет `<font>` и ссылки
 * на слова словаря (`bword://`, `entry://`). Скрипты, стили, картинки и обработчики событий выбрасываются.
 */

/** Теги, которые остаются как есть. */
const ALLOWED = new Set([
  'a', 'abbr', 'b', 'big', 'blockquote', 'br', 'code', 'dd', 'del', 'div', 'dl', 'dt', 'em', 'font', 'hr', 'i',
  'ins', 'li', 'ol', 'p', 'pre', 's', 'small', 'span', 'strike', 'strong', 'sub', 'sup', 'table', 'tbody', 'td',
  'tfoot', 'th', 'thead', 'tr', 'tt', 'u', 'ul',
]);
/** Теги, которые выбрасываются вместе с содержимым. Остальные незнакомые заменяются содержимым. */
const DROPPED = new Set([
  'audio', 'button', 'canvas', 'embed', 'form', 'head', 'iframe', 'img', 'input', 'link', 'math', 'meta',
  'noscript', 'object', 'picture', 'script', 'select', 'source', 'style', 'svg', 'template', 'textarea',
  'title', 'video',
]);
/** Классы оформления статей (src-tauri/src/dict: dsl.rs, html.rs). */
const CLASSES = new Set([
  'm0', 'm1', 'm2', 'm3', 'm4', 'm5', 'm6', 'm7', 'm8', 'm9', 'trn', 'ex', 'com', 'p', 'opt', 't', 'k', 'c', 'url',
  'sub', 'lang',
]);
const COLOR = /^#?[a-z0-9]{1,24}$/i;
const WORD_LINK = /^(?:bword|entry):\/\//i;

export function sanitize(html: string): string {
  const source = new DOMParser().parseFromString(html, 'text/html').body;
  const target = document.createElement('div');
  copyChildren(source, target);
  return target.innerHTML;
}

function copyChildren(from: Node, to: Node): void {
  for (const child of Array.from(from.childNodes)) {
    if (child.nodeType === Node.TEXT_NODE) {
      to.appendChild(document.createTextNode(child.textContent ?? ''));
      continue;
    }
    if (child.nodeType !== Node.ELEMENT_NODE) continue;
    const element = child as Element;
    const name = element.localName;
    if (DROPPED.has(name)) continue;
    if (/^h[1-6]$/.test(name)) {
      const heading = document.createElement('div');
      const bold = document.createElement('b');
      copyChildren(element, bold);
      heading.appendChild(bold);
      to.appendChild(heading);
      continue;
    }
    if (!ALLOWED.has(name)) {
      copyChildren(element, to);
      continue;
    }
    const copy = document.createElement(name);
    const classes = (element.getAttribute('class') ?? '').split(/\s+/).filter((c) => CLASSES.has(c));
    if (classes.length) copy.setAttribute('class', classes.join(' '));
    if (name === 'font') {
      const color = element.getAttribute('color');
      if (color && COLOR.test(color)) copy.setAttribute('color', color);
    } else if (name === 'a') {
      const href = element.getAttribute('href');
      if (href && WORD_LINK.test(href)) copy.setAttribute('href', href);
    } else if (name === 'td' || name === 'th') {
      for (const attr of ['colspan', 'rowspan']) {
        const value = element.getAttribute(attr);
        if (value && /^\d{1,2}$/.test(value)) copy.setAttribute(attr, value);
      }
    }
    copyChildren(element, copy);
    to.appendChild(copy);
  }
}

/** Слово из ссылки статьи (`bword://слово`); null — ссылка не на слово. */
export function linkedWord(href: string | null): string | null {
  if (!href || !WORD_LINK.test(href)) return null;
  const word = href.replace(WORD_LINK, '');
  try {
    return decodeURIComponent(word).trim() || null;
  } catch {
    return word.trim() || null;
  }
}
