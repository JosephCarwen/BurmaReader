/** Формы множественного числа по правилам Intl.PluralRules. */
export interface PluralForms {
  one: string;
  few?: string;
  many?: string;
  other: string;
}

const pluralRulesCache = new Map<string, Intl.PluralRules>();
const numberFormatCache = new Map<string, Intl.NumberFormat>();

export function pluralize(locale: string, n: number, forms: PluralForms): string {
  let rules = pluralRulesCache.get(locale);
  if (!rules) {
    rules = new Intl.PluralRules(locale);
    pluralRulesCache.set(locale, rules);
  }
  const category = rules.select(n) as keyof PluralForms;
  return forms[category] ?? forms.other;
}

export function formatNumber(locale: string, n: number): string {
  let format = numberFormatCache.get(locale);
  if (!format) {
    format = new Intl.NumberFormat(locale);
    numberFormatCache.set(locale, format);
  }
  return format.format(n);
}
