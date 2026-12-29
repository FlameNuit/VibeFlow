//! Lexical index (BM25) of a store, kept in a folder.

use crate::RagError;
use std::path::Path;
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, Occur, Query, TermQuery};
use tantivy::schema::{
    Field, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions, Value,
};
use tantivy::tokenizer::{AsciiFoldingFilter, LowerCaser, RemoveLongFilter, TextAnalyzer};
use tantivy::{Index, IndexWriter, TantivyDocument, Term};

const TOKENIZER: &str = "folded";
/// Smallest memory accepted by the library.
const MEMORY: usize = 15_000_000;

fn err(e: impl std::fmt::Display) -> RagError {
    RagError(format!("Keyword index: {e}"))
}

fn schema() -> (Schema, Field, Field) {
    let mut s = Schema::builder();
    let id = s.add_text_field("id", STRING | STORED);
    let text = s.add_text_field(
        "text",
        TextOptions::default().set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(TOKENIZER)
                .set_index_option(IndexRecordOption::WithFreqs),
        ),
    );
    (s.build(), id, text)
}

/// Lower case, without accents; no stemming, since the language is unknown.
fn analyzer() -> TextAnalyzer {
    TextAnalyzer::builder(tantivy::tokenizer::SimpleTokenizer::default())
        .filter(RemoveLongFilter::limit(80))
        .filter(LowerCaser)
        .filter(AsciiFoldingFilter)
        .build()
}

pub fn exists(dir: &Path) -> bool {
    dir.join("meta.json").exists()
}

/// Removes and adds texts `(id, text)`; an existing identifier is replaced.
pub fn write(dir: &Path, removed: &[String], added: &[(String, String)]) -> Result<(), RagError> {
    let (schema, id, text) = schema();
    let index = if exists(dir) {
        Index::open_in_dir(dir).map_err(err)?
    } else {
        std::fs::create_dir_all(dir).map_err(err)?;
        Index::create_in_dir(dir, schema).map_err(err)?
    };
    index.tokenizers().register(TOKENIZER, analyzer());
    let mut w: IndexWriter = index.writer_with_num_threads(1, MEMORY).map_err(err)?;
    for i in removed.iter().chain(added.iter().map(|a| &a.0)) {
        w.delete_term(Term::from_field_text(id, i));
    }
    for (i, t) in added {
        let mut d = TantivyDocument::default();
        d.add_text(id, i);
        d.add_text(text, t);
        w.add_document(d).map_err(err)?;
    }
    w.commit().map_err(err)?;
    w.wait_merging_threads().map_err(err)
}

/// Best texts for the words of a question, with their BM25 score.
pub fn search(dir: &Path, query: &str, limit: usize) -> Result<Vec<(String, f32)>, RagError> {
    if !exists(dir) {
        return Err(RagError("Keyword index missing — reindex the store".into()));
    }
    let (_, id, text) = schema();
    let index = Index::open_in_dir(dir).map_err(err)?;
    let mut words: Vec<String> = vec![];
    let mut a = analyzer();
    let mut stream = a.token_stream(query);
    while let Some(t) = stream.next() {
        if !words.contains(&t.text) {
            words.push(t.text.clone());
        }
    }
    if words.is_empty() || limit == 0 {
        return Ok(vec![]);
    }
    let terms = words
        .iter()
        .map(|w| {
            let q = TermQuery::new(Term::from_field_text(text, w), IndexRecordOption::WithFreqs);
            (Occur::Should, Box::new(q) as Box<dyn Query>)
        })
        .collect();
    let searcher = index.reader().map_err(err)?.searcher();
    let top = searcher
        .search(
            &BooleanQuery::new(terms),
            &TopDocs::with_limit(limit).order_by_score(),
        )
        .map_err(err)?;
    top.into_iter()
        .map(|(score, at)| {
            let d: TantivyDocument = searcher.doc(at).map_err(err)?;
            let i = d.get_first(id).and_then(|v| v.as_str()).unwrap_or_default();
            Ok((i.to_string(), score))
        })
        .collect()
}
