/** Как sort::fold в ядре: нижний регистр, «ё» → «е», схлопнутые пробелы. */
export function fold(s: string): string {
  return s.toLowerCase().replaceAll('ё', 'е').replace(/\s+/g, ' ').trim();
}

/** Значение для строки поиска с точным совпадением: "=Имя" (кавычки внутри удваиваются). */
export function exact(value: string): string {
  return `"=${value.replaceAll('"', '""')}"`;
}

/** Условия строки поиска: части через пробел; пробелы внутри кавычек не делят. */
export function splitClauses(query: string): string[] {
  const out: string[] = [];
  let current = '';
  let quoted = false;
  for (let i = 0; i < query.length; i++) {
    const ch = query[i];
    if (ch === '"') {
      if (quoted && query[i + 1] === '"') {
        current += '""';
        i++;
        continue;
      }
      quoted = !quoted;
      current += ch;
    } else if (!quoted && /\s/.test(ch)) {
      if (current) out.push(current);
      current = '';
    } else {
      current += ch;
    }
  }
  if (current) out.push(current);
  return out;
}

/**
 * Добавляет условие в строку поиска (negated — с минусом, «исключить») или убирает его,
 * если оно там уже есть. Противоположная форма того же условия при этом убирается.
 */
export function toggleClause(query: string, clause: string, negated = false): string {
  const wanted = negated ? `-${clause}` : clause;
  const clauses = splitClauses(query);
  const had = clauses.includes(wanted);
  const rest = clauses.filter((c) => c !== clause && c !== `-${clause}`);
  if (!had) rest.push(wanted);
  return rest.join(' ');
}
