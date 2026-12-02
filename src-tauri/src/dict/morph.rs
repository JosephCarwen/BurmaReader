//! Ключ поиска и начальные формы слова: «books» → «book», «went» → «go», «книги» → «книга»,
//! «учится» → «учиться». Правила грубые и дают лишние формы — каждую проверяет индекс,
//! в ответ идут только те, что есть в словарях.

/// Знаков в основе слова, к которой приставляется окончание начальной формы, не меньше.
const MIN_STEM: usize = 2;

/// Ключ слова в индексе: нижний регистр, ё → е, без ударений, мягких переносов и невидимых знаков,
/// апострофы и дефисы одного вида, пробелы по одному. При изменении — увеличить `index::VERSION`.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        let c = match c {
            '\u{301}'
            | '\u{300}'
            | '\u{AD}'
            | '\u{200B}'..='\u{200D}'
            | '\u{2060}'
            | '\u{FEFF}' => continue,
            '\u{2019}' | '\u{2018}' | '\u{2BC}' | '\u{60}' | '\u{B4}' => '\'',
            '\u{2010}' | '\u{2011}' => '-',
            c if c.is_whitespace() => {
                space = true;
                continue;
            }
            c => c,
        };
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        for c in c.to_lowercase() {
            out.push(if c == '\u{451}' { '\u{435}' } else { c });
        }
    }
    out
}

/// Ключ и начальные формы (сначала сам ключ, дальше — по порядку правил, без повторов).
/// У фразы меняются первое и последнее слово: «looked after» → «look after».
pub fn candidates(key: &str) -> Vec<String> {
    let mut out = vec![key.to_string()];
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    match (key.split_once(' '), key.rsplit_once(' ')) {
        (Some((first, rest)), Some((init, last))) => {
            for form in forms(first) {
                push(format!("{form} {rest}"));
            }
            for form in forms(last) {
                push(format!("{init} {form}"));
            }
        }
        _ => forms(key).into_iter().for_each(push),
    }
    out
}

/// Начальные формы одного слова (без него самого).
fn forms(word: &str) -> Vec<String> {
    let mut out = Vec::new();
    let cyrillic = word.chars().any(|c| ('\u{430}'..='\u{44f}').contains(&c));
    if cyrillic {
        russian(word, &mut out);
    } else if word
        .chars()
        .all(|c| c.is_ascii_alphabetic() || c == '\'' || c == '-')
    {
        english(word, &mut out);
    }
    out.retain(|f| f != word);
    let mut seen = std::collections::HashSet::new();
    out.retain(|f| seen.insert(f.clone()));
    out
}

/// Правила: окончание формы → окончания начальной формы.
type Rules = &'static [(&'static str, &'static [&'static str])];

fn apply(word: &str, rules: Rules, min_stem: usize, out: &mut Vec<String>) {
    for (suffix, endings) in rules {
        if let Some(stem) = word.strip_suffix(suffix)
            && stem.chars().count() >= min_stem
        {
            for ending in *endings {
                out.push(format!("{stem}{ending}"));
            }
        }
    }
}

fn irregular(word: &str, table: Rules, out: &mut Vec<String>) {
    for (base, forms) in table {
        if forms.contains(&word) {
            out.push((*base).to_string());
        }
    }
}

const EN_IRREGULAR: Rules = &[
    ("be", &["am", "is", "are", "was", "were", "been", "being"]),
    ("have", &["has", "had", "having"]),
    ("do", &["does", "did", "done", "doing"]),
    ("go", &["goes", "went", "gone"]),
    ("arise", &["arose", "arisen"]),
    ("awake", &["awoke", "awoken"]),
    ("bear", &["bore", "borne", "born"]),
    ("beat", &["beaten"]),
    ("become", &["became"]),
    ("begin", &["began", "begun"]),
    ("bend", &["bent"]),
    ("bet", &["betting"]),
    ("bind", &["bound"]),
    ("bite", &["bit", "bitten"]),
    ("bleed", &["bled"]),
    ("blow", &["blew", "blown"]),
    ("break", &["broke", "broken"]),
    ("breed", &["bred"]),
    ("bring", &["brought"]),
    ("build", &["built"]),
    ("burn", &["burnt"]),
    ("buy", &["bought"]),
    ("catch", &["caught"]),
    ("choose", &["chose", "chosen"]),
    ("cling", &["clung"]),
    ("come", &["came"]),
    ("creep", &["crept"]),
    ("deal", &["dealt"]),
    ("dig", &["dug"]),
    ("draw", &["drew", "drawn"]),
    ("dream", &["dreamt"]),
    ("drink", &["drank", "drunk"]),
    ("drive", &["drove", "driven"]),
    ("eat", &["ate", "eaten"]),
    ("fall", &["fell", "fallen"]),
    ("feed", &["fed"]),
    ("feel", &["felt"]),
    ("fight", &["fought"]),
    ("find", &["found"]),
    ("flee", &["fled"]),
    ("fly", &["flew", "flown", "flies"]),
    ("forbid", &["forbade", "forbidden"]),
    ("forget", &["forgot", "forgotten"]),
    ("forgive", &["forgave", "forgiven"]),
    ("freeze", &["froze", "frozen"]),
    ("get", &["got", "gotten"]),
    ("give", &["gave", "given"]),
    ("grind", &["ground"]),
    ("grow", &["grew", "grown"]),
    ("hang", &["hung"]),
    ("hear", &["heard"]),
    ("hide", &["hid", "hidden"]),
    ("hold", &["held"]),
    ("keep", &["kept"]),
    ("kneel", &["knelt"]),
    ("know", &["knew", "known"]),
    ("lay", &["laid"]),
    ("lead", &["led"]),
    ("lean", &["leant"]),
    ("leap", &["leapt"]),
    ("learn", &["learnt"]),
    ("leave", &["left"]),
    ("lend", &["lent"]),
    ("lie", &["lay", "lain", "lying"]),
    ("light", &["lit"]),
    ("lose", &["lost"]),
    ("make", &["made"]),
    ("mean", &["meant"]),
    ("meet", &["met"]),
    ("overcome", &["overcame"]),
    ("pay", &["paid"]),
    ("ride", &["rode", "ridden"]),
    ("ring", &["rang", "rung"]),
    ("rise", &["rose", "risen"]),
    ("run", &["ran"]),
    ("say", &["said"]),
    ("see", &["saw", "seen"]),
    ("seek", &["sought"]),
    ("sell", &["sold"]),
    ("send", &["sent"]),
    ("shake", &["shook", "shaken"]),
    ("shine", &["shone"]),
    ("shoot", &["shot"]),
    ("show", &["shown"]),
    ("shrink", &["shrank", "shrunk"]),
    ("sing", &["sang", "sung"]),
    ("sink", &["sank", "sunk"]),
    ("sit", &["sat"]),
    ("sleep", &["slept"]),
    ("slide", &["slid"]),
    ("speak", &["spoke", "spoken"]),
    ("speed", &["sped"]),
    ("spend", &["spent"]),
    ("spin", &["spun"]),
    ("spit", &["spat"]),
    ("spring", &["sprang", "sprung"]),
    ("stand", &["stood"]),
    ("steal", &["stole", "stolen"]),
    ("stick", &["stuck"]),
    ("sting", &["stung"]),
    ("stink", &["stank", "stunk"]),
    ("stride", &["strode"]),
    ("strike", &["struck"]),
    ("strive", &["strove", "striven"]),
    ("swear", &["swore", "sworn"]),
    ("sweep", &["swept"]),
    ("swim", &["swam", "swum"]),
    ("swing", &["swung"]),
    ("take", &["took", "taken"]),
    ("teach", &["taught"]),
    ("tear", &["tore", "torn"]),
    ("tell", &["told"]),
    ("think", &["thought"]),
    ("throw", &["threw", "thrown"]),
    ("tread", &["trod", "trodden"]),
    ("understand", &["understood"]),
    ("wake", &["woke", "woken"]),
    ("wear", &["wore", "worn"]),
    ("weave", &["wove", "woven"]),
    ("weep", &["wept"]),
    ("win", &["won"]),
    ("wind", &["wound"]),
    ("withdraw", &["withdrew", "withdrawn"]),
    ("write", &["wrote", "written"]),
    ("man", &["men"]),
    ("woman", &["women"]),
    ("child", &["children"]),
    ("foot", &["feet"]),
    ("tooth", &["teeth"]),
    ("goose", &["geese"]),
    ("mouse", &["mice"]),
    ("louse", &["lice"]),
    ("ox", &["oxen"]),
    ("person", &["people"]),
    ("good", &["better", "best"]),
    ("well", &["better", "best"]),
    ("bad", &["worse", "worst"]),
    ("far", &["further", "furthest", "farther", "farthest"]),
    ("little", &["less", "least"]),
    ("much", &["more", "most"]),
    ("many", &["more", "most"]),
    ("old", &["elder", "eldest"]),
];

const EN_RULES: Rules = &[
    ("ies", &["y", "ie"]),
    ("ied", &["y", "ie"]),
    ("ier", &["y"]),
    ("iest", &["y"]),
    ("ily", &["y"]),
    ("ying", &["ie", "y"]),
    ("ves", &["f", "fe"]),
    ("ses", &["s"]),
    ("xes", &["x"]),
    ("zes", &["z"]),
    ("ches", &["ch"]),
    ("shes", &["sh"]),
    ("oes", &["o"]),
    ("s", &[""]),
    ("ed", &["", "e"]),
    ("ing", &["", "e"]),
    ("er", &["", "e"]),
    ("est", &["", "e"]),
    ("ly", &["", "le"]),
    ("ness", &[""]),
];

fn english(word: &str, out: &mut Vec<String>) {
    irregular(word, EN_IRREGULAR, out);
    if let Some(stem) = word.strip_suffix("'s").or_else(|| word.strip_suffix('\'')) {
        out.push(stem.to_string());
        english(stem, out);
        return;
    }
    if word.ends_with("ss") {
        return;
    }
    apply(word, EN_RULES, MIN_STEM, out);
    // Удвоенная согласная: stopped → stop, running → run, bigger → big.
    for suffix in ["ed", "ing", "er", "est"] {
        if let Some(stem) = word.strip_suffix(suffix) {
            let bytes = stem.as_bytes();
            let n = bytes.len();
            if n >= 3 && bytes[n - 1] == bytes[n - 2] && !b"aeiouls".contains(&bytes[n - 1]) {
                out.push(stem[..n - 1].to_string());
            }
        }
    }
}

const RU_IRREGULAR: Rules = &[
    (
        "идти",
        &[
            "иду",
            "идешь",
            "идет",
            "идем",
            "идете",
            "идут",
            "шел",
            "шла",
            "шло",
            "шли",
        ],
    ),
    (
        "пойти",
        &[
            "пойду",
            "пойдешь",
            "пойдет",
            "пойдем",
            "пойдете",
            "пойдут",
            "пошел",
            "пошла",
            "пошло",
            "пошли",
        ],
    ),
    (
        "прийти",
        &[
            "приду",
            "придешь",
            "придет",
            "придем",
            "придете",
            "придут",
            "пришел",
            "пришла",
            "пришло",
            "пришли",
        ],
    ),
    (
        "уйти",
        &[
            "уйду",
            "уйдешь",
            "уйдет",
            "уйдем",
            "уйдете",
            "уйдут",
            "ушел",
            "ушла",
            "ушло",
            "ушли",
        ],
    ),
    (
        "выйти",
        &[
            "выйду",
            "выйдешь",
            "выйдет",
            "выйдем",
            "выйдете",
            "выйдут",
            "вышел",
            "вышла",
            "вышло",
            "вышли",
        ],
    ),
    (
        "найти",
        &[
            "найду",
            "найдешь",
            "найдет",
            "найдем",
            "найдете",
            "найдут",
            "нашел",
            "нашла",
            "нашло",
            "нашли",
        ],
    ),
    (
        "войти",
        &[
            "войду",
            "войдешь",
            "войдет",
            "войдем",
            "войдете",
            "войдут",
            "вошел",
            "вошла",
            "вошло",
            "вошли",
        ],
    ),
    (
        "хотеть",
        &["хочу", "хочешь", "хочет", "хотим", "хотите", "хотят"],
    ),
    (
        "мочь",
        &[
            "могу",
            "можешь",
            "может",
            "можем",
            "можете",
            "могут",
            "мог",
            "могла",
            "могло",
            "могли",
        ],
    ),
    (
        "есть",
        &[
            "ем",
            "ешь",
            "ест",
            "едим",
            "едите",
            "едят",
            "ел",
            "ела",
            "ело",
            "ели",
        ],
    ),
    ("дать", &["дам", "дашь", "даст", "дадим", "дадите", "дадут"]),
    (
        "быть",
        &[
            "буду",
            "будешь",
            "будет",
            "будем",
            "будете",
            "будут",
            "был",
            "была",
            "было",
            "были",
        ],
    ),
    (
        "лечь",
        &[
            "лягу",
            "ляжешь",
            "ляжет",
            "ляжем",
            "ляжете",
            "лягут",
            "лег",
            "легла",
            "легло",
            "легли",
        ],
    ),
    (
        "сесть",
        &[
            "сяду",
            "сядешь",
            "сядет",
            "сядем",
            "сядете",
            "сядут",
            "сел",
            "села",
            "село",
            "сели",
        ],
    ),
    (
        "взять",
        &[
            "возьму",
            "возьмешь",
            "возьмет",
            "возьмем",
            "возьмете",
            "возьмут",
        ],
    ),
    (
        "жить",
        &["живу", "живешь", "живет", "живем", "живете", "живут"],
    ),
    ("пить", &["пью", "пьешь", "пьет", "пьем", "пьете", "пьют"]),
    (
        "бежать",
        &["бегу", "бежишь", "бежит", "бежим", "бежите", "бегут"],
    ),
    ("ехать", &["еду", "едешь", "едет", "едем", "едете", "едут"]),
    ("человек", &["люди", "людей", "людям", "людьми", "людях"]),
    ("ребенок", &["дети", "детей", "детям", "детьми", "детях"]),
    (
        "мать",
        &[
            "матери",
            "матерью",
            "матерей",
            "матерям",
            "матерями",
            "матерях",
        ],
    ),
    (
        "дочь",
        &[
            "дочери",
            "дочерью",
            "дочерей",
            "дочерям",
            "дочерьми",
            "дочерях",
        ],
    ),
    ("путь", &["пути", "путем"]),
    ("хороший", &["лучше", "лучший"]),
    ("плохой", &["хуже", "худший"]),
    ("большой", &["больше", "больший"]),
    ("маленький", &["меньше", "меньший"]),
];

/// Существительные и прилагательные.
const RU_NOMINAL: Rules = &[
    ("енами", &["я"]),
    ("енам", &["я"]),
    ("енах", &["я"]),
    ("енем", &["я"]),
    ("ени", &["я"]),
    ("ена", &["я"]),
    ("ами", &["а", "", "о", "ь"]),
    ("ями", &["я", "ь", "е", "й"]),
    ("ыми", &["ый"]),
    ("ими", &["ий", "ой"]),
    ("ого", &["ый", "ой", "ий"]),
    ("его", &["ий"]),
    ("ому", &["ый", "ой", "ий"]),
    ("ему", &["ий"]),
    ("ая", &["ый", "ой", "ий"]),
    ("яя", &["ий"]),
    ("ое", &["ый", "ой", "ий"]),
    ("ее", &["ий", "ый"]),
    ("ые", &["ый"]),
    ("ие", &["ий", "ой"]),
    ("ую", &["ый", "ой", "ий"]),
    ("юю", &["ий"]),
    ("ым", &["ый"]),
    ("им", &["ий", "ой"]),
    ("ых", &["ый"]),
    ("их", &["ий", "ой"]),
    ("ой", &["ый", "ий", "а"]),
    ("ою", &["ый", "ой", "а"]),
    ("ею", &["я", "ий"]),
    ("ей", &["ий", "я", "ь", "", "е", "ья", "ый"]),
    ("ий", &["ия", "ие"]),
    ("ам", &["а", "", "о", "ь"]),
    ("ям", &["я", "ь", "е", "й"]),
    ("ах", &["а", "", "о", "ь"]),
    ("ях", &["я", "ь", "е", "й"]),
    ("ом", &["", "о"]),
    ("ем", &["ь", "й", "е"]),
    ("ов", &[""]),
    ("ев", &["й", "ь"]),
    ("ью", &["ь"]),
    ("ек", &["ка", "ко"]),
    ("ок", &["ка", "ко"]),
    ("ен", &["на"]),
    ("ы", &["а", ""]),
    ("и", &["а", "я", "ь", "", "й", "е"]),
    ("а", &["", "о"]),
    ("я", &["ь", "й", "е"]),
    ("у", &["", "о", "а"]),
    ("ю", &["ь", "й", "е", "я"]),
    ("е", &["", "а", "о", "я", "ь", "й"]),
    ("о", &[""]),
    ("ь", &["я"]),
];

/// Глаголы (без -ся).
const RU_VERBAL: Rules = &[
    ("уешь", &["овать", "евать"]),
    ("уете", &["овать", "евать"]),
    ("уйте", &["овать", "евать"]),
    ("юешь", &["евать"]),
    ("юете", &["евать"]),
    ("ует", &["овать", "евать"]),
    ("уем", &["овать", "евать"]),
    ("уют", &["овать", "евать"]),
    ("юет", &["евать"]),
    ("юем", &["евать"]),
    ("юют", &["евать"]),
    ("ую", &["овать", "евать"]),
    ("уй", &["овать", "евать"]),
    ("уя", &["овать", "евать"]),
    ("юю", &["евать"]),
    ("ешь", &["ть", "ти", "уть"]),
    ("ете", &["ть", "ти", "уть"]),
    ("ишь", &["ить", "еть", "ать", "ять"]),
    ("ите", &["ить", "еть", "ать", "ять", "ти"]),
    ("йте", &["ть"]),
    ("вши", &["ть"]),
    ("ет", &["ть", "ти", "уть"]),
    ("ем", &["ть", "ти", "уть"]),
    ("ют", &["ть"]),
    ("ут", &["ти", "уть", "ть"]),
    ("ит", &["ить", "еть", "ать", "ять"]),
    ("им", &["ить", "еть", "ать", "ять"]),
    ("ят", &["ить", "еть", "ять"]),
    ("ат", &["ать", "ить"]),
    ("ла", &["ть", "ти"]),
    ("ло", &["ть", "ти"]),
    ("ли", &["ть", "ти"]),
    ("жу", &["дить", "зить", "деть", "зать"]),
    ("шу", &["сить", "сать", "хать"]),
    ("чу", &["тить", "тать", "кать"]),
    ("щу", &["стить", "тить", "скать"]),
    ("лю", &["ить", "еть", "ать"]),
    ("ю", &["ть", "ить", "еть", "ять"]),
    ("у", &["ить", "еть", "ать", "ти", "уть"]),
    ("л", &["ть"]),
    ("й", &["ть"]),
    ("и", &["ить", "ти"]),
    ("я", &["ть", "ить", "еть"]),
    ("в", &["ть"]),
];

fn russian(word: &str, out: &mut Vec<String>) {
    irregular(word, RU_IRREGULAR, out);
    if let Some(stem) = word.strip_suffix("ся").or_else(|| word.strip_suffix("сь"))
        && stem.chars().count() >= 3
    {
        // Возвратный глагол: начальная форма с -ся, потом без него.
        let mut verbs = Vec::new();
        if stem.ends_with("ть") || stem.ends_with("ти") || stem.ends_with("чь") {
            verbs.push(stem.to_string());
        }
        irregular(stem, RU_IRREGULAR, &mut verbs);
        apply(stem, RU_VERBAL, MIN_STEM, &mut verbs);
        for verb in &verbs {
            let ending = if verb.ends_with("ти") {
                "сь"
            } else {
                "ся"
            };
            out.push(format!("{verb}{ending}"));
        }
        out.extend(verbs);
        return;
    }
    apply(word, RU_NOMINAL, MIN_STEM, out);
    apply(word, RU_VERBAL, MIN_STEM, out);
    // Основа с беглой гласной (дня → день, отца → отец) и род. п. мн. ч. без окончания (книг → книга).
    let last = word.chars().last().unwrap_or(' ');
    if is_consonant(last) {
        out.push(format!("{word}а"));
        out.push(format!("{word}о"));
        if matches!(last, 'с' | 'з') {
            out.push(format!("{word}ти"));
        }
        if matches!(last, 'г' | 'к') {
            out.push(format!("{}чь", &word[..word.len() - last.len_utf8()]));
        }
    }
    for (suffix, soft) in [
        ("а", false),
        ("у", false),
        ("ом", false),
        ("е", false),
        ("ы", false),
        ("ов", false),
        ("я", true),
        ("ю", true),
        ("ем", true),
        ("и", true),
        ("ей", true),
    ] {
        if let Some(stem) = word.strip_suffix(suffix) {
            fleeting(stem, soft, out);
        }
    }
}

fn is_consonant(c: char) -> bool {
    "бвгджзклмнпрстфхцчшщ".contains(c)
}

/// Основа без беглой гласной → с ней: «отц» → «отец», «сн» → «сон», «дн» → «день», «льв» → «лев».
fn fleeting(stem: &str, soft: bool, out: &mut Vec<String>) {
    let chars: Vec<char> = stem.chars().collect();
    let n = chars.len();
    if n < 2 || !is_consonant(chars[n - 1]) {
        return;
    }
    let head: String = chars[..n - 1].iter().collect();
    let last = chars[n - 1];
    if chars[n - 2] == 'ь' {
        let head: String = chars[..n - 2].iter().collect();
        out.push(format!("{head}е{last}"));
        return;
    }
    if !is_consonant(chars[n - 2]) {
        return;
    }
    if soft {
        out.push(format!("{head}е{last}ь"));
    } else {
        out.push(format!("{head}е{last}"));
        out.push(format!("{head}о{last}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(word: &str, base: &str) -> bool {
        candidates(&fold(word)).iter().any(|c| c == base)
    }

    #[test]
    fn folds() {
        assert_eq!(fold("  Ёжик\u{301}  в\u{AD}  тумане "), "ежик в тумане");
        assert_eq!(fold("Don\u{2019}t"), "don't");
    }

    #[test]
    fn english_forms() {
        for (word, base) in [
            ("books", "book"),
            ("went", "go"),
            ("studies", "study"),
            ("stopped", "stop"),
            ("making", "make"),
            ("bigger", "big"),
            ("wolves", "wolf"),
            ("children", "child"),
            ("John's", "john"),
            ("looked after", "look after"),
            ("ice creams", "ice cream"),
        ] {
            assert!(has(word, base), "{word} → {base}");
        }
    }

    #[test]
    fn russian_forms() {
        for (word, base) in [
            ("книги", "книга"),
            ("книг", "книга"),
            ("столом", "стол"),
            ("ночью", "ночь"),
            ("здания", "здание"),
            ("линий", "линия"),
            ("времени", "время"),
            ("дня", "день"),
            ("отца", "отец"),
            ("красного", "красный"),
            ("синюю", "синий"),
            ("русские", "русский"),
            ("большую", "большой"),
            ("читаю", "читать"),
            ("говоришь", "говорить"),
            ("смотрят", "смотреть"),
            ("рисуют", "рисовать"),
            ("крикнул", "крикнуть"),
            ("несла", "нести"),
            ("хожу", "ходить"),
            ("люблю", "любить"),
            ("учится", "учиться"),
            ("улыбнулась", "улыбнуться"),
            ("шёл", "идти"),
            ("Ёлки", "елка"),
        ] {
            assert!(
                has(word, base),
                "{word} → {base}: {:?}",
                candidates(&fold(word))
            );
        }
    }
}
