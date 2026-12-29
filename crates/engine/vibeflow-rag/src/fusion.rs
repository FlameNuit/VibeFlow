//! Fusion of the results and context given to the model (§10.2).

use std::collections::HashMap;

/// Constant of the Reciprocal Rank Fusion.
pub const RRF_K: f32 = 60.0;

/// Score of each result: the sum of 1 / (k + rank) over the lists, the rank starting at 1.
pub fn rrf<'a>(lists: impl IntoIterator<Item = &'a [String]>, k: f32) -> Vec<(String, f32)> {
    let mut scores: HashMap<&str, f32> = HashMap::new();
    for list in lists {
        for (i, id) in list.iter().enumerate() {
            *scores.entry(id).or_default() += 1.0 / (k + i as f32 + 1.0);
        }
    }
    let mut out: Vec<(String, f32)> = scores.into_iter().map(|(i, s)| (i.into(), s)).collect();
    sort(&mut out);
    out
}

/// Best first; equal scores keep a stable order.
pub fn sort(list: &mut [(String, f32)]) {
    list.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
}

/// Brings the scores between 0 and 1, the best one being 1.
pub fn normalize(list: &mut [(String, f32)]) {
    let max = list.iter().map(|x| x.1).fold(0.0, f32::max);
    if max > 0.0 {
        list.iter_mut().for_each(|x| x.1 = (x.1 / max).max(0.0));
    }
}

/// Estimated number of tokens: four characters each.
pub fn tokens(t: &str) -> usize {
    t.chars().count().div_ceil(4)
}

#[derive(Debug, Clone)]
pub struct Passage {
    /// Source document, for the grouping.
    pub document: String,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Context {
    pub text: String,
    pub tokens: usize,
    /// Passages kept, in the order of their numbers.
    pub used: Vec<usize>,
}

/// Numbered passages, best first and grouped by document, then the facts of the graph, within a
/// budget of tokens.
pub fn context(passages: &[Passage], facts: &[String], max_tokens: usize) -> Context {
    let mut order: Vec<usize> = vec![];
    for (i, p) in passages.iter().enumerate() {
        if passages[..i].iter().all(|q| q.document != p.document) {
            order.extend((i..passages.len()).filter(|j| passages[*j].document == p.document));
        }
    }
    // The best ones are chosen first, then put in order.
    let cost = |i: usize| tokens(&passages[i].text) + tokens(&passages[i].title) + 4;
    let (mut left, mut kept) = (max_tokens, vec![false; passages.len()]);
    for (i, k) in kept.iter_mut().enumerate() {
        if cost(i) <= left {
            left -= cost(i);
            *k = true;
        }
    }
    let mut c = Context::default();
    for i in order.into_iter().filter(|i| kept[*i]) {
        c.used.push(i);
        let p = &passages[i];
        let title = if p.title.is_empty() {
            String::new()
        } else {
            format!(" {}", p.title)
        };
        c.text
            .push_str(&format!("[{}]{title}\n{}\n\n", c.used.len(), p.text.trim()));
    }
    let mut head = "Known relations:\n";
    for f in facts {
        let line = format!("- {f}\n");
        let n = tokens(&line) + tokens(head);
        if n > left {
            break;
        }
        left -= n;
        c.text.push_str(std::mem::take(&mut head));
        c.text.push_str(&line);
    }
    c.text.truncate(c.text.trim_end().len());
    c.tokens = tokens(&c.text);
    c
}
