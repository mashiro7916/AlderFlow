//! File-name postings for an immutable catalogue. Hash collisions only add
//! candidates: every row is checked by the actual query before it is shown.
mod term;
use super::{MediaInfo, Row, Totals};
use regex::{Regex, RegexBuilder};
use std::sync::atomic::{AtomicBool, Ordering};
use term::Term;

type Answer<T> = Result<T, String>;
const CHAR_KEYS: usize = 1 << 14;
const PAIR_KEYS: usize = 1 << 17;
const KEYS: usize = CHAR_KEYS + PAIR_KEYS;
const MAX_TERMS: usize = 128;

fn check(stop: &AtomicBool) -> Answer<()> {
    if stop.load(Ordering::Relaxed) {
        Err("已取消搜尋".into())
    } else {
        Ok(())
    }
}

fn single(c: char) -> usize {
    c as usize % CHAR_KEYS
}
fn pair(a: char, b: char) -> usize {
    let (a, b) = (a as u32, b as u32);
    // Keep ASCII pairs separate from the hashed Unicode region.
    CHAR_KEYS
        + if a < 128 && b < 128 {
            ((a << 7) | b) as usize
        } else {
            let v = a.wrapping_mul(0x9e37_79b1) ^ b.wrapping_mul(0x85eb_ca6b);
            16384 + ((v ^ (v >> 16)) as usize % (PAIR_KEYS - 16384))
        }
}

pub struct NameIndex {
    offsets: Vec<usize>,
    // Sorted document IDs, delta-encoded with unsigned base-128 integers.
    postings: Vec<u8>,
}

impl NameIndex {
    pub fn build(names: &[String], stop: &AtomicBool) -> Answer<Self> {
        check(stop)?;
        if names.len() > u32::MAX as usize {
            return Err(crate::tr!("搜尋項目超出索引容量。", "検索項目が上限を超えています。", "Search results exceed the index limit.").into());
        }
        // Two passes avoid an unbounded map or per-document allocations.
        // Repeated letters/pairs in one name are written only once.
        let walk = |emit: &mut dyn FnMut(usize, u32)| -> Answer<()> {
            let mut prev = vec![0u32; KEYS];
            for (idx, name) in names.iter().enumerate() {
                if idx & 2047 == 0 {
                    check(stop)?;
                }
                let id = (idx + 1) as u32;
                let mut post = |key: usize| {
                    let delta = id - prev[key];
                    if delta != 0 {
                        prev[key] = id;
                        emit(key, delta);
                    }
                };
                let mut last = None;
                for c in name.chars() {
                    post(single(c));
                    if let Some(a) = last {
                        post(pair(a, c));
                    }
                    last = Some(c);
                }
            }
            check(stop)
        };
        let mut offsets = vec![0usize; KEYS + 1];
        walk(&mut |k, n| offsets[k + 1] += (32 - n.leading_zeros()).div_ceil(7) as usize)?;
        for k in 0..KEYS {
            offsets[k + 1] += offsets[k];
        }
        let mut postings = Vec::new();
        postings
            .try_reserve_exact(offsets[KEYS])
            .map_err(|_| crate::tr!("記憶體不足，無法建立檔名索引。", "メモリ不足でファイル名インデックスを作成できません。", "Not enough memory to index file names."))?;
        postings.resize(offsets[KEYS], 0u8);
        let mut pos = offsets[..KEYS].to_vec();
        walk(&mut |k, mut n| {
            loop {
                let b = (n & 127) as u8;
                n >>= 7;
                postings[pos[k]] = if n == 0 { b } else { b | 128 };
                pos[k] += 1;
                if n == 0 {
                    break;
                }
            }
        })?;
        Ok(Self { offsets, postings })
    }

    fn length(&self, k: usize) -> usize {
        self.offsets[k + 1] - self.offsets[k]
    }

    fn read(&self, k: usize, stop: &AtomicBool) -> Answer<Vec<usize>> {
        let mut out = Vec::new();
        let (mut id, mut shift) = (0usize, 0usize);
        for (i, &b) in self.postings[self.offsets[k]..self.offsets[k + 1]]
            .iter()
            .enumerate()
        {
            if i & 8191 == 0 {
                check(stop)?;
            }
            id += ((b & 127) as usize) << shift;
            if b < 128 {
                out.push(id - 1);
                shift = 0;
            } else {
                shift += 7;
            }
        }
        Ok(out)
    }

    fn rare(&self, chars: &[char]) -> Option<usize> {
        if chars.len() == 1 {
            return Some(single(chars[0]));
        }
        chars
            .windows(2)
            .map(|p| pair(p[0], p[1]))
            .min_by_key(|&k| self.length(k))
    }

    fn literal(&self, s: &str, stop: &AtomicBool) -> Answer<Option<Vec<usize>>> {
        let chars: Vec<_> = s.chars().collect();
        let Some(key) = self.rare(&chars) else {
            return Ok(None);
        };
        let ids = self.read(key, stop)?;
        // A second selective pair is worthwhile on common names. All remaining
        // characters are checked by contains(), not by decoding more lists.
        if ids.len() > 1024 {
            if let Some(other) = chars
                .windows(2)
                .map(|p| pair(p[0], p[1]))
                .filter(|&k| k != key && self.length(k) <= self.length(key).saturating_mul(3))
                .min_by_key(|&k| self.length(k))
            {
                return Ok(Some(combine(ids, self.read(other, stop)?, false, stop)?));
            }
        }
        Ok(Some(ids))
    }
}

// Merge sorted postings in linear time, without a hash table of result IDs.
fn combine(a: Vec<usize>, b: Vec<usize>, union: bool, stop: &AtomicBool) -> Answer<Vec<usize>> {
    let mut out = Vec::with_capacity(if union {
        a.len().max(b.len())
    } else {
        a.len().min(b.len())
    });
    let (mut i, mut j) = (0, 0);
    let mut steps = 0usize;
    while i < a.len() && j < b.len() {
        if steps & 8191 == 0 {
            check(stop)?;
        }
        steps += 1;
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => {
                if union {
                    out.push(a[i]);
                }
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                if union {
                    out.push(b[j]);
                }
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                out.push(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
    if union {
        out.extend_from_slice(&a[i..]);
        out.extend_from_slice(&b[j..]);
    }
    Ok(out)
}

struct Fuzzy {
    needle: Vec<char>,
    edits: usize,
}
impl Fuzzy {
    fn new(s: &str) -> Answer<Self> {
        let needle: Vec<_> = s.chars().collect();
        let edits = match needle.len() {
            0 => return Err(crate::tr!("請輸入模糊搜尋的檔名。", "あいまい検索するファイル名を入力してください。", "Enter a file name for fuzzy search.").into()),
            1..=2 => 0,
            3..=7 => 1,
            8..=256 => 2,
            _ => return Err(crate::tr!("模糊搜尋每個關鍵字最多 256 字元。", "あいまい検索のキーワードは 256 文字以内にしてください。", "Use at most 256 characters per fuzzy search term.").into()),
        };
        Ok(Self { needle, edits })
    }

    fn candidates(&self, index: &NameIndex, stop: &AtomicBool) -> Answer<Option<Vec<usize>>> {
        // One adjacent transposition can touch two disjoint pieces. With 2k+1
        // pieces at least one must survive k edits verbatim.
        let n = 2 * self.edits + 1;
        let mut keys = Vec::new();
        for p in 0..n {
            let part = &self.needle[p * self.needle.len() / n..(p + 1) * self.needle.len() / n];
            let Some(k) = index.rare(part) else {
                return Ok(None);
            };
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        let mut out = Vec::new();
        for k in keys {
            let ids = index.read(k, stop)?;
            out = if out.is_empty() {
                ids
            } else {
                combine(out, ids, true, stop)?
            };
        }
        Ok(Some(out))
    }

    fn matches(&self, name: &str) -> bool {
        let n = self.needle.len();
        // Free prefixes and suffixes: match a misspelt fragment anywhere in
        // the name. Each row depends only on the two previous rows.
        let mut a = [0u16; 257];
        let mut b = [0u16; 257];
        let mut c = [0u16; 257];
        for (i, v) in b[..=n].iter_mut().enumerate() {
            *v = i as u16;
        }
        let mut last = None;
        for ch in name.chars() {
            c[0] = 0;
            for j in 1..=n {
                let mut v =
                    (b[j - 1] + u16::from(self.needle[j - 1] != ch)).min(b[j].min(c[j - 1]) + 1);
                if j >= 2 && self.needle[j - 2] == ch && last == Some(self.needle[j - 1]) {
                    v = v.min(a[j - 2] + 1);
                }
                c[j] = v;
            }
            if c[n] as usize <= self.edits {
                return true;
            }
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut b, &mut c);
            last = Some(ch);
        }
        false
    }
}

#[derive(Clone, Copy)]
enum Bound {
    Eq(f64),
    Gt(f64),
    Ge(f64),
    Lt(f64),
    Le(f64),
    Span(f64, f64),
}
impl Bound {
    fn parse(s: &str, duration: bool) -> Answer<Self> {
        let value = |part: &str| -> Answer<f64> {
            let bad = || {
                crate::tf!("{} 條件格式不正確：{s}", "{} の形式が正しくありません。{s}", "Invalid {} filter. {s}",
                    if duration { crate::tr!("片長", "再生時間", "duration") } else { crate::tr!("解析度", "解像度", "resolution") }
                )
            };
            let part = part.trim();
            let (v, factor) = if duration {
                if let Some(v) = part.strip_suffix('h') {
                    (v, 3600.)
                } else if let Some(v) = part.strip_suffix('m') {
                    (v, 60.)
                } else {
                    (part.trim_end_matches('s'), 1.)
                }
            } else {
                (part.trim_end_matches("px"), 1.)
            };
            let n = v.parse::<f64>().map_err(|_| bad())? * factor;
            if !n.is_finite() || n < 0. {
                Err(bad())
            } else {
                Ok(n)
            }
        };
        Ok(if let Some((a, b)) = s.split_once("..") {
            let (a, b) = (value(a)?, value(b)?);
            if b < a {
                return Err(crate::tr!("範圍的上限不能小於下限。", "上限は下限以上にしてください。", "The upper limit must be at least the lower limit.").into());
            }
            Self::Span(a, b)
        } else if let Some(v) = s.strip_prefix(">=") {
            Self::Ge(value(v)?)
        } else if let Some(v) = s.strip_prefix("<=") {
            Self::Le(value(v)?)
        } else if let Some(v) = s.strip_prefix('>') {
            Self::Gt(value(v)?)
        } else if let Some(v) = s.strip_prefix('<') {
            Self::Lt(value(v)?)
        } else {
            Self::Eq(value(s.strip_prefix('=').unwrap_or(s))?)
        })
    }
    fn accepts(self, n: f64) -> bool {
        if n <= 0. || !n.is_finite() {
            return false;
        }
        match self {
            Self::Eq(x) => n == x,
            Self::Gt(x) => n > x,
            Self::Ge(x) => n >= x,
            Self::Lt(x) => n < x,
            Self::Le(x) => n <= x,
            Self::Span(a, b) => (a..=b).contains(&n),
        }
    }
}

fn codec(s: &str) -> String {
    let v = s
        .trim()
        .to_ascii_uppercase()
        .replace(['.', '-', '_', ' '], "");
    match v.as_str() {
        "H265" | "HVC1" | "HEV1" => "HEVC".to_owned(),
        "H264" | "AVC" | "AVC1" | "X264" => "H264".to_owned(),
        "JPG" => "JPEG".to_owned(),
        "AV01" => "AV1".to_owned(),
        "VP09" => "VP9".to_owned(),
        "VP08" => "VP8".to_owned(),
        _ => v,
    }
}

enum Media {
    Width(Bound),
    Height(Bound),
    Duration(Bound),
    Codec(String),
}
impl Media {
    fn matches(&self, m: &MediaInfo) -> bool {
        match self {
            Self::Width(b) => b.accepts(m.width as f64),
            Self::Height(b) => b.accepts(m.height as f64),
            Self::Duration(b) => b.accepts(m.duration),
            Self::Codec(s) => !m.codec.is_empty() && *s == codec(&m.codec),
        }
    }
}

fn regex(s: &str, icase: bool) -> Answer<Regex> {
    RegexBuilder::new(s)
        .case_insensitive(icase)
        .size_limit(2 << 20)
        .dfa_size_limit(2 << 20)
        .build()
        .map_err(|e| crate::tf!("正規表示式無效：{e}", "正規表現が無効です。{e}", "Invalid regular expression. {e}"))
}

enum Pattern {
    Literal(String),
    Fuzzy(Fuzzy),
    Regex(Regex),
    Glob(Regex, String),
}
impl Pattern {
    fn parse(s: &str, fuzzy: bool) -> Answer<Self> {
        if s.is_empty() {
            return Err(crate::tr!("請輸入搜尋條件的值。", "検索条件の値を入力してください。", "Enter a filter value.").into());
        }
        if s.contains(['*', '?']) {
            let mut rule = String::from(r"\A");
            for c in s.chars() {
                match c {
                    '*' => rule.push_str(".*"),
                    '?' => rule.push('.'),
                    _ => rule.push_str(&regex::escape(&c.to_string())),
                }
            }
            rule.push_str(r"\z");
            let longest = s.split(['*', '?']).max_by_key(|v| v.len()).unwrap_or("");
            Ok(Self::Glob(regex(&rule, false)?, longest.to_owned()))
        } else if fuzzy {
            Ok(Self::Fuzzy(Fuzzy::new(s)?))
        } else {
            Ok(Self::Literal(s.to_owned()))
        }
    }
    fn matches(&self, value: &str) -> bool {
        match self {
            Self::Literal(s) => value.contains(s.as_str()),
            Self::Fuzzy(f) => f.matches(value),
            Self::Regex(re) | Self::Glob(re, _) => re.is_match(value),
        }
    }
}

enum Expr {
    All(Vec<Expr>),
    Any(Vec<Expr>),
    Not(Box<Expr>),
    File(Term),
    Name(Pattern),
    Path(Pattern),
    Extension(Pattern),
    Media(Media),
}

impl Expr {
    fn word(raw: &str, quoted: bool, fuzzy: bool) -> Answer<Self> {
        let s = raw.to_lowercase();
        if !quoted {
            if let Some((key, v)) = s.split_once(':') {
                return Ok(match key {
                    "width" => Self::Media(Media::Width(Bound::parse(v, false)?)),
                    "height" => Self::Media(Media::Height(Bound::parse(v, false)?)),
                    "duration" => Self::Media(Media::Duration(Bound::parse(v, true)?)),
                    "codec" => {
                        let c = codec(v);
                        if c.is_empty() {
                            return Err(crate::tr!("請輸入編碼，例如 codec:H264。", "コーデックを入力してください（例：codec:H264）。", "Enter a codec, such as codec:H264.").into());
                        }
                        Self::Media(Media::Codec(c))
                    }
                    "regex" | "re" => {
                        if v.is_empty() {
                            return Err(crate::tr!("請輸入正規表示式。", "正規表現を入力してください。", "Enter a regular expression.").into());
                        }
                        Self::Name(Pattern::Regex(regex(raw.split_once(':').unwrap().1, true)?))
                    }
                    "name" | "fuzzy" => Self::Name(Pattern::parse(v, key == "fuzzy")?),
                    "path" => Self::Path(Pattern::parse(&v.replace('/', "\\"), false)?),
                    "ext" if v.contains(['*', '?']) => {
                        Self::Extension(Pattern::parse(v.trim_start_matches('.'), false)?)
                    }
                    "ext" | "drive" | "type" | "size" | "modified" | "older" | "empty" => {
                        Self::File(Term::parse(raw)?)
                    }
                    _ if s.contains(['\\', '/']) => {
                        Self::Path(Pattern::parse(&s.replace('/', "\\"), false)?)
                    }
                    _ => Self::Name(Pattern::parse(&s, fuzzy)?),
                });
            }
        }
        if s.contains(['\\', '/']) {
            return Ok(Self::Path(Pattern::parse(&s.replace('/', "\\"), false)?));
        }
        Ok(Self::Name(Pattern::parse(&s, fuzzy && !quoted)?))
    }

    fn needs_media(&self) -> bool {
        match self {
            Self::Media(_) => true,
            Self::All(v) | Self::Any(v) => v.iter().any(Self::needs_media),
            Self::Not(x) => x.needs_media(),
            _ => false,
        }
    }
    fn and(mut v: Vec<Self>) -> Self {
        // Evaluate cheap conditions before opening any media file.
        v.sort_by_key(Self::needs_media);
        if v.len() == 1 {
            v.pop().unwrap()
        } else {
            Self::All(v)
        }
    }
    fn matches(
        &self,
        r: &Row,
        name: &str,
        t: Totals,
        m: &mut dyn FnMut() -> Option<MediaInfo>,
    ) -> bool {
        match self {
            Self::All(v) => v.iter().all(|x| x.matches(r, name, t, m)),
            Self::Any(v) => v.iter().any(|x| x.matches(r, name, t, m)),
            Self::Not(x) => !x.matches(r, name, t, m),
            Self::File(test) => test.matches(r, name, t, false),
            Self::Name(p) => p.matches(name),
            Self::Path(p) => p.matches(&r.path.to_string_lossy().to_lowercase()),
            Self::Extension(p) => {
                !r.dir
                    && r.path
                        .extension()
                        .is_some_and(|v| p.matches(&v.to_string_lossy().to_lowercase()))
            }
            Self::Media(test) => !r.dir && !r.online && m().is_some_and(|v| test.matches(&v)),
        }
    }
    fn candidates(&self, idx: &NameIndex, stop: &AtomicBool) -> Answer<Option<Vec<usize>>> {
        check(stop)?;
        match self {
            Self::Name(Pattern::Literal(s) | Pattern::Glob(_, s)) => idx.literal(s, stop),
            Self::Name(Pattern::Fuzzy(f)) => f.candidates(idx, stop),
            Self::File(Term::Ext(v)) if !v.is_empty() && v != "(無副檔名)" => {
                idx.literal(&format!(".{v}"), stop)
            }
            Self::All(terms) | Self::Any(terms) => {
                let union = matches!(self, Self::Any(_));
                let mut result: Option<Vec<usize>> = None;
                for term in terms {
                    let Some(ids) = term.candidates(idx, stop)? else {
                        if union {
                            return Ok(None);
                        }
                        continue;
                    };
                    result = Some(match result {
                        None => ids,
                        Some(prev) => combine(prev, ids, union, stop)?,
                    });
                    if !union && result.as_ref().is_some_and(Vec::is_empty) {
                        break;
                    }
                }
                Ok(result)
            }
            // A complement of a candidate superset can hide true matches.
            // NOT, metadata, paths and general regular expressions need no pruning.
            _ => Ok(None),
        }
    }
}

enum Token {
    Open,
    Close,
    And,
    Or,
    Not,
    Word(String, bool),
}

fn tokenize(text: &str) -> Answer<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&head) = chars.peek() {
        if head.is_whitespace() {
            chars.next();
            continue;
        }
        if tokens.len() >= MAX_TERMS {
            return Err(crate::tr!("搜尋條件過多，請縮小範圍。", "検索条件が多すぎます。", "Too many filters. Narrow the search.").into());
        }
        match head {
            '(' => {
                chars.next();
                tokens.push(Token::Open);
                continue;
            }
            ')' => {
                chars.next();
                tokens.push(Token::Close);
                continue;
            }
            '-' => {
                let mut after = chars.clone();
                after.next();
                if after.peek().is_some_and(|c| !c.is_whitespace()) {
                    chars.next();
                    tokens.push(Token::Not);
                    continue;
                }
            }
            _ => {}
        }
        let literal = head == '"';
        let mut word = String::new();
        let mut quote = false;
        let mut verbatim = false;
        let mut depth = 0usize;
        let mut brackets = false;
        let mut escaped = false;
        while let Some(&ch) = chars.peek() {
            if !quote && ch.is_whitespace() {
                break;
            }
            if ch == '"' && !escaped {
                quote = !quote;
                chars.next();
                continue;
            }
            if !quote && !escaped {
                if verbatim {
                    if ch == '[' {
                        brackets = true;
                    }
                    if ch == ']' {
                        brackets = false;
                    }
                    if !brackets && ch == '(' {
                        depth += 1;
                    }
                    if !brackets && ch == ')' {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    }
                } else if ch == '(' || ch == ')' {
                    break;
                }
            }
            // A path ending in '\' must not escape the closing quote. Only
            // regular expressions interpret backslash as an escape here.
            escaped = verbatim && ch == '\\' && !escaped;
            word.push(ch);
            chars.next();
            if ch == ':' {
                verbatim |= word.eq_ignore_ascii_case("regex:")
                    || word.eq_ignore_ascii_case("re:")
                    || word.eq_ignore_ascii_case("ext:");
            }
        }
        if quote {
            return Err(crate::tr!("搜尋詞缺少結尾的雙引號。", "引用符が閉じていません。", "Missing a closing double quote.").into());
        }
        if word.is_empty() {
            return Err(crate::tr!("搜尋詞不能是空白引號。", "引用符の中に検索語を入力してください。", "Enter a search term inside the quotes.").into());
        }
        tokens.push(if !literal && word.eq_ignore_ascii_case("AND") {
            Token::And
        } else if !literal && word.eq_ignore_ascii_case("OR") {
            Token::Or
        } else if !literal && word.eq_ignore_ascii_case("NOT") {
            Token::Not
        } else {
            Token::Word(word, literal)
        });
    }
    Ok(tokens)
}

struct Parser {
    parts: std::iter::Peekable<std::vec::IntoIter<Token>>,
    fuzzy: bool,
}

impl Parser {
    fn parse(text: &str, fuzzy: bool) -> Answer<Expr> {
        let mut p = Self {
            parts: tokenize(text)?.into_iter().peekable(),
            fuzzy,
        };
        if p.parts.peek().is_none() {
            return Ok(Expr::All(vec![]));
        }
        let result = p.or(0)?;
        if p.parts.peek().is_some() {
            return Err(crate::tr!("多餘的右括號。", "閉じ括弧が多すぎます。", "Unexpected closing parenthesis.").into());
        }
        Ok(result)
    }
    fn or(&mut self, depth: usize) -> Answer<Expr> {
        let first = self.and(depth)?;
        if !matches!(self.parts.peek(), Some(Token::Or)) {
            return Ok(first);
        }
        let mut v = vec![first];
        while matches!(self.parts.peek(), Some(Token::Or)) {
            self.parts.next();
            v.push(self.and(depth)?);
        }
        v.sort_by_key(Expr::needs_media);
        Ok(Expr::Any(v))
    }
    fn and(&mut self, depth: usize) -> Answer<Expr> {
        let mut v = vec![self.atom(depth)?];
        loop {
            match self.parts.peek() {
                Some(Token::And) => {
                    self.parts.next();
                }
                None | Some(Token::Or | Token::Close) => break,
                _ => {}
            }
            v.push(self.atom(depth)?);
        }
        Ok(Expr::and(v))
    }
    fn atom(&mut self, depth: usize) -> Answer<Expr> {
        if depth > 24 {
            return Err(crate::tr!("搜尋括號或排除條件的層數過多。", "括弧や除外条件の階層が深すぎます。", "Too many nested groups or exclusions.").into());
        }
        match self.parts.next() {
            Some(Token::Word(s, quoted)) => Expr::word(&s, quoted, self.fuzzy),
            Some(Token::Not) => Ok(Expr::Not(Box::new(self.atom(depth + 1)?))),
            Some(Token::Open) => {
                let expr = self.or(depth + 1)?;
                if !matches!(self.parts.next(), Some(Token::Close)) {
                    return Err(crate::tr!("搜尋條件缺少右括號。", "検索条件に閉じ括弧がありません。", "Missing a closing parenthesis.").into());
                }
                Ok(expr)
            }
            _ => Err(crate::tr!("缺少搜尋詞，請檢查括號和 AND、OR、NOT。", "検索語がありません。括弧と AND、OR、NOT を確認してください。", "Missing search term. Check parentheses and AND, OR, NOT.").into()),
        }
    }
}

pub struct Query(Expr);
impl Query {
    pub fn parse(text: &str, mode: u8) -> Answer<Self> {
        if text.len() > 8192 {
            return Err(crate::tr!("搜尋條件太長。", "検索条件が長すぎます。", "Search query too long.").into());
        }
        if mode == 2 && !text.is_empty() {
            return Ok(Self(Expr::Name(Pattern::Regex(regex(text, true)?))));
        }
        Ok(Self(Parser::parse(text, mode == 1)?))
    }
    pub fn parse_with_filters(text: &str, mode: u8, filters: &str) -> Answer<Self> {
        let main = Self::parse(text, mode)?;
        if filters.trim().is_empty() {
            return Ok(main);
        }
        let filters = Self::parse(filters, 0)?;
        Ok(Self(Expr::and(vec![main.0, filters.0])))
    }
    pub fn needs_media(&self) -> bool {
        self.0.needs_media()
    }
    pub fn candidates(&self, index: &NameIndex, stop: &AtomicBool) -> Answer<Option<Vec<usize>>> {
        self.0.candidates(index, stop)
    }
    pub fn matches(
        &self,
        row: &Row,
        name: &str,
        total: Totals,
        media: &mut dyn FnMut() -> Option<MediaInfo>,
    ) -> bool {
        let mut cached = None;
        self.0.matches(row, name, total, &mut || {
            cached.get_or_insert_with(&mut *media).clone()
        })
    }
}
