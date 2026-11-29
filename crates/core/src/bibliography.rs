use crate::archive::{BundleEntry, write_single};
use crate::assets::outside_workspace;
use crate::journal::digest;
use crate::package::Package;
use crate::paths::is_reparse_point;
use crate::records::{normalize, record_page, require_record};
use crate::{
    Error, Fields, ImportIntent, ImportRequest, Kind, Record, RecordQuery, ReferenceChoice, Result,
    Workspace,
};
use biblatex::{
    Bibliography, Chunk, ChunksExt, Entry, EntryType, RawBibliography, RawChunk, Spanned,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use uuid::Uuid;

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_RECORDS: usize = 10_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BibliographyFormat {
    Bibtex,
    Ris,
    Csv,
}

impl BibliographyFormat {
    pub fn for_path(path: &Path) -> Result<Self> {
        match path
            .extension()
            .and_then(|part| part.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("bib") => Ok(Self::Bibtex),
            Some("ris") => Ok(Self::Ris),
            Some("csv") => Ok(Self::Csv),
            _ => Err(Error::new(
                "INVALID_INPUT",
                "请选择 .bib、.ris 或 .csv 文献文件",
            )),
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Bibtex => "bibtex",
            Self::Ris => "ris",
            Self::Csv => "csv",
        }
    }
}

impl Workspace {
    pub fn bibliography_preview(&self, path: &Path) -> Result<Value> {
        self.bibliography_preview_with_choices(path, BTreeMap::new(), None, None)
    }

    pub fn bibliography_preview_with_choices(
        &self,
        path: &Path,
        choices: BTreeMap<String, ReferenceChoice>,
        expected_fingerprint: Option<&str>,
        reviewed_revision: Option<i64>,
    ) -> Result<Value> {
        let package = read_bibliography(path)?;
        verify_source(&package, &choices, expected_fingerprint)?;
        if !choices.is_empty() && reviewed_revision.is_none() {
            return Err(Error::new(
                "INVALID_INPUT",
                "处理文献冲突时请提供核对的工作区修订",
            ));
        }
        let fingerprint = package.fingerprint.clone();
        let rows = package.records.iter().map(|row| {
            json!({"key": row.record_key, "title": row.fields["title"], "authors": row.fields["authors"], "doi": row.fields.get("doi")})
        }).collect::<Vec<_>>();
        let mut result = self
            .preview_loaded_import(package, import_request(path, choices))
            .map_err(|mut error| {
                if reviewed_revision
                    .zip(error.details["workspace_revision"].as_i64())
                    .is_some_and(|(expected, actual)| expected != actual)
                {
                    return Error::new("PLAN_STALE", "工作区已变化，请重新核对文献冲突");
                }
                if error.code == "REFERENCE_REVIEW_REQUIRED"
                    || (error.code == "IMPORT_MAPPING_CONFLICT"
                        && error.details["reference_skip_supported"] == true)
                {
                    error.details["source_fingerprint"] = json!(fingerprint);
                }
                error
            })?;
        if reviewed_revision
            .is_some_and(|expected| result["workspace_revision"].as_i64() != Some(expected))
        {
            return Err(Error::new("PLAN_STALE", "工作区已变化，请重新核对文献冲突"));
        }
        result["references"] = json!(rows);
        result["source_fingerprint"] = json!(fingerprint);
        Ok(result)
    }

    pub fn bibliography_import(&self, path: &Path, operation: Uuid, plan: String) -> Result<Value> {
        self.bibliography_import_with_choices(path, operation, plan, BTreeMap::new(), None)
    }

    pub fn bibliography_import_with_choices(
        &self,
        path: &Path,
        operation: Uuid,
        plan: String,
        choices: BTreeMap<String, ReferenceChoice>,
        expected_fingerprint: Option<&str>,
    ) -> Result<Value> {
        let package = read_bibliography(path)?;
        verify_source(&package, &choices, expected_fingerprint)?;
        self.apply_loaded_import(operation, package, import_request(path, choices), plan)
    }

    pub fn bibliography_export(
        &self,
        path: &Path,
        format: BibliographyFormat,
        ids: Option<Vec<Uuid>>,
        include_archived: bool,
    ) -> Result<Value> {
        let output = outside_workspace(self, path)?;
        self.read(|db, _| {
            let mut rows = Vec::new();
            if let Some(ids) = ids {
                let mut seen = HashSet::new();
                for id in ids.into_iter().filter(|id| seen.insert(*id)) {
                    let record = require_record(db, id)?;
                    if record.kind != Kind::Reference || record.deleted_at.is_some()
                        || (!include_archived && record.archived_at.is_some()) {
                        return Err(Error::new("INVALID_INPUT", "所选文献当前不可导出"));
                    }
                    rows.push(record);
                }
            } else {
                let mut cursor = None;
                loop {
                    let page = record_page(db, RecordQuery {
                        kind: Some(Kind::Reference), include_archived, cursor, limit: Some(1000),
                        ..Default::default()
                    })?;
                    rows.extend(page.items);
                    if page.next_cursor.is_none() { break; }
                    cursor = page.next_cursor;
                }
            }
            if rows.is_empty() {
                return Err(Error::new("INVALID_INPUT", "当前范围没有可导出的参考文献"));
            }
            rows.sort_by_cached_key(|row| (normalize(row.title()), row.id));
            let mut document = String::new();
            if format == BibliographyFormat::Csv {
                document.push_str("\u{feff}id,title,type,authors,year,venue,publisher,doi,identifiers,url,abstract,keywords,tags,reading_status,verification_status,source,source_note\r\n");
            }
            for row in &rows {
                match format {
                    BibliographyFormat::Bibtex => write_bibtex(&mut document, row)?,
                    BibliographyFormat::Ris => write_ris(&mut document, row),
                    BibliographyFormat::Csv => write_csv(&mut document, row),
                }
            }
            let entry = BundleEntry::bytes("bibliography", document.into_bytes());
            write_single(&entry, &output)?;
            Ok(json!({"path":output,"format":format,"records":rows.len(),"size_bytes":entry.size,"sha256":entry.sha256}))
        })
    }
}

fn verify_source(
    package: &Package,
    choices: &BTreeMap<String, ReferenceChoice>,
    expected_fingerprint: Option<&str>,
) -> Result<()> {
    if !choices.is_empty() && expected_fingerprint.is_none() {
        return Err(Error::new(
            "INVALID_INPUT",
            "处理文献冲突时请提供来源文件指纹",
        ));
    }
    if expected_fingerprint.is_some_and(|expected| expected != package.fingerprint) {
        return Err(Error::new(
            "SOURCE_CHANGED",
            "文献文件已变化，请重新导入并核对冲突",
        ));
    }
    Ok(())
}

fn import_request(path: &Path, choices: BTreeMap<String, ReferenceChoice>) -> ImportRequest {
    ImportRequest {
        path: path.to_owned(),
        intent: Some(ImportIntent::PortableCreate),
        reference_choices: choices,
        ..Default::default()
    }
}

fn read_bibliography(path: &Path) -> Result<Package> {
    let format = BibliographyFormat::for_path(path)?;
    if format == BibliographyFormat::Csv {
        return Err(Error::new(
            "INVALID_INPUT",
            "文献导入支持 .bib 或 .ris 文件",
        ));
    }
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || is_reparse_point(&metadata) {
        return Err(Error::new("UNSAFE_PATH", "请选择普通文献文件"));
    }
    if metadata.len() > MAX_BYTES {
        return Err(Error::new("FILE_TOO_LARGE", "文献文件超过 16 MiB"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::new("FILE_TOO_LARGE", "文献文件超过 16 MiB"));
    }
    let contents = std::str::from_utf8(&bytes)
        .map_err(|_| Error::new("INVALID_UTF8", "请选择 UTF-8 编码的文献文件"))?
        .trim_start_matches('\u{feff}');
    let fields = match format {
        BibliographyFormat::Bibtex => parse_bibtex(contents)?,
        BibliographyFormat::Ris => parse_ris(contents)?,
        BibliographyFormat::Csv => unreachable!("CSV 文献清单仅供导出"),
    };
    if fields.is_empty() {
        return Err(format_error("文件中没有可导入的文献"));
    }
    if fields.len() > MAX_RECORDS {
        return Err(Error::new(
            "PACKAGE_LIMIT_EXCEEDED",
            "单次导入最多 10,000 条文献",
        ));
    }
    Package::from_bibliography(format.code(), digest(&bytes), bytes.len() as u64, fields)
}

fn write_csv(document: &mut String, record: &Record) {
    let mut columns = vec![record.id.to_string()];
    for field in [
        "title",
        "type",
        "authors",
        "year",
        "venue",
        "publisher",
        "doi",
        "identifiers",
        "url",
        "abstract",
        "keywords",
        "tags",
        "reading_status",
        "verification_status",
        "source",
        "source_note",
    ] {
        let value = &record.fields[field];
        columns.push(match (field, value) {
            ("source", _) => record.source.clone(),
            (_, Value::Null) => String::new(),
            (_, Value::String(value)) => value.clone(),
            ("authors" | "keywords" | "tags", Value::Array(values)) => values
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" | "),
            _ => value.to_string(),
        });
    }
    document.push_str(
        &columns
            .iter()
            .map(|value| crate::export::csv_cell(value))
            .collect::<Vec<_>>()
            .join(","),
    );
    document.push_str("\r\n");
}

fn format_error(message: impl Into<String>) -> Error {
    Error::new("INVALID_BIBLIOGRAPHY", message)
}

#[derive(Default)]
struct Metadata {
    title: String,
    kind: &'static str,
    authors: Vec<String>,
    year: Option<u32>,
    venue: String,
    publisher: String,
    doi: String,
    url: String,
    abstract_text: String,
    keywords: Vec<String>,
    isbn: String,
    arxiv: String,
}

impl Metadata {
    fn fields(self, label: &str) -> Result<Fields> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err(format_error(format!("{label} 缺少文献标题")));
        }
        let mut fields = Fields::from_iter([
            ("title".into(), json!(title)),
            ("type".into(), json!(self.kind)),
            ("authors".into(), json!(self.authors)),
        ]);
        if let Some(year) = self.year {
            fields.insert("year".into(), json!(year));
        }
        let url = self.url.trim();
        for (key, value) in [
            ("venue", self.venue.trim()),
            ("publisher", self.publisher.trim()),
            ("doi", strip_doi(&self.doi)),
            ("url", if is_web_url(url) { url } else { "" }),
            ("abstract", self.abstract_text.trim()),
        ] {
            if !value.is_empty() {
                fields.insert(key.into(), json!(value));
            }
        }
        if !self.keywords.is_empty() {
            fields.insert("keywords".into(), json!(self.keywords));
        }
        let mut identifiers = BTreeMap::new();
        if let Some(isbn) = isbn_digits(&self.isbn) {
            identifiers.insert("isbn", isbn);
        }
        let arxiv = self.arxiv.trim();
        if !arxiv.is_empty() {
            identifiers.insert("arxiv", arxiv.to_owned());
        }
        if !identifiers.is_empty() {
            fields.insert("identifiers".into(), json!(identifiers));
        }
        Ok(fields)
    }
}

fn strip_doi(value: &str) -> &str {
    let value = value.trim();
    [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi:",
    ]
    .iter()
    .find_map(|prefix| {
        value
            .get(..prefix.len())
            .filter(|part| part.eq_ignore_ascii_case(prefix))
            .map(|_| value[prefix.len()..].trim())
    })
    .unwrap_or(value)
}

fn is_web_url(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, rest)| {
        (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !rest.is_empty()
    })
}

fn isbn_digits(value: &str) -> Option<String> {
    let trimmed = value.trim().strip_prefix("ISBN ").unwrap_or(value.trim());
    let digits: String = trimmed
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-')
        .collect();
    let valid = |s: &str| s.bytes().all(|ch| ch.is_ascii_digit());
    ((digits.len() == 13 && valid(&digits))
        || (digits.len() == 10
            && (valid(&digits) || digits.strip_suffix(['x', 'X']).is_some_and(valid))))
    .then(|| digits.to_ascii_uppercase())
}

fn publication_year(value: &str) -> Option<u32> {
    let year = value.trim().split(['/', '-']).next()?.trim();
    if year.len() > 4 || !year.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    year.parse::<u32>()
        .ok()
        .filter(|year| (1..=9999).contains(year))
}

fn parse_bibtex(input: &str) -> Result<Vec<Fields>> {
    let raw = RawBibliography::parse(input)
        .map_err(|error| format_error(format!("BibTeX 无法解析：{error}")))?;
    if raw.entries.len() > MAX_RECORDS {
        return Err(Error::new(
            "PACKAGE_LIMIT_EXCEEDED",
            "单次导入最多 10,000 条文献",
        ));
    }
    validate_bib_dependencies(&raw)?;
    let bibliography = Bibliography::from_raw(raw)
        .map_err(|error| format_error(format!("BibTeX 无法解析：{error}")))?;
    bibliography
        .iter()
        .filter(|entry| !matches!(entry.entry_type, EntryType::XData | EntryType::Set))
        .map(|entry| {
            let text = |keys: &[&str]| {
                keys.iter()
                    .find_map(|key| {
                        entry
                            .get(key)
                            .map(ChunksExt::format_verbatim)
                            .filter(|value| !value.trim().is_empty())
                    })
                    .unwrap_or_default()
            };
            let type_name = entry.entry_type.to_string().to_ascii_lowercase();
            let arxiv = if text(&["eprinttype", "archiveprefix"]).eq_ignore_ascii_case("arxiv") {
                text(&["eprint"])
            } else {
                String::new()
            };
            let kind = match type_name.as_str() {
                "article" | "periodical" => "article",
                "inproceedings" | "conference" | "proceedings" | "mvproceedings" => "conference",
                "book" | "mvbook" | "booklet" | "inbook" | "incollection" | "collection" => "book",
                "phdthesis" | "mastersthesis" | "thesis" => "thesis",
                "report" | "techreport" => "report",
                "standard" => "standard",
                "manual" if text(&["type"]).eq_ignore_ascii_case("standard") => "standard",
                "unpublished" => "preprint",
                "misc" | "online" if !arxiv.is_empty() => "preprint",
                _ => "other",
            };
            let authors = entry
                .author()
                .ok()
                .map(|people| {
                    people
                        .into_iter()
                        .map(|person| person.to_string())
                        .collect()
                })
                .unwrap_or_default();
            Metadata {
                title: text(&["title"]),
                kind,
                authors,
                year: publication_year(&text(&["year", "date"])),
                venue: text(&["journaltitle", "journal", "booktitle"]),
                publisher: text(&["publisher", "institution", "school"]),
                doi: text(&["doi"]),
                url: text(&["url"]),
                abstract_text: text(&["abstract"]),
                keywords: text(&["keywords"])
                    .split([',', ';'])
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .collect(),
                isbn: if matches!(type_name.as_str(), "book" | "mvbook" | "booklet") {
                    text(&["isbn"])
                } else {
                    String::new()
                },
                arxiv,
            }
            .fields(&format!("BibTeX 条目 {}", entry.key))
        })
        .collect()
}

type BibGraph<'a> = HashMap<&'a str, (u64, Vec<&'a str>)>;

fn validate_bib_dependencies(raw: &RawBibliography<'_>) -> Result<()> {
    // Check the size and depth before resolving recursive abbreviations or parent entries.
    let abbreviations: BibGraph<'_> = raw
        .abbreviations
        .iter()
        .map(|item| {
            let mut bytes = 1;
            let mut dependencies = Vec::new();
            for chunk in &item.value.v {
                match chunk.v {
                    RawChunk::Normal(text) => bytes += text.len() as u64,
                    RawChunk::Abbreviation(key) => dependencies.push(key),
                }
            }
            (item.key.v, (bytes, dependencies))
        })
        .collect();
    let mut memo = HashMap::new();
    let mut stack = HashSet::new();
    let mut expanded = 0u64;
    for item in &raw.entries {
        for field in &item.v.fields {
            for chunk in &field.value.v {
                expanded = expanded.saturating_add(match chunk.v {
                    RawChunk::Normal(text) => text.len() as u64,
                    RawChunk::Abbreviation(key) => {
                        bib_weight(key, &abbreviations, &mut memo, &mut stack)?.0
                    }
                });
                if expanded > MAX_BYTES * 2 {
                    return Err(format_error("BibTeX 字段展开后超过可处理大小"));
                }
            }
        }
    }
    let dependency_field =
        |key: &str| key.eq_ignore_ascii_case("crossref") || key.eq_ignore_ascii_case("xdata");
    if !raw.entries.iter().any(|entry| {
        entry
            .v
            .fields
            .iter()
            .any(|field| dependency_field(field.key.v))
    }) {
        return Ok(());
    }
    // Resolve the field values without letting the parser follow any parent references yet.
    let mut flat = raw.clone();
    for item in &mut flat.entries {
        item.v.fields.retain(|field| {
            !field.key.v.eq_ignore_ascii_case("researchatlas-crossref")
                && !field.key.v.eq_ignore_ascii_case("researchatlas-xdata")
        });
        for field in &mut item.v.fields {
            if field.key.v.eq_ignore_ascii_case("crossref") {
                field.key.v = "researchatlas-crossref";
            } else if field.key.v.eq_ignore_ascii_case("xdata") {
                field.key.v = "researchatlas-xdata";
            }
        }
    }
    let flat = Bibliography::from_raw(flat)
        .map_err(|error| format_error(format!("BibTeX 无法解析：{error}")))?;
    let parents: BibGraph<'_> = flat
        .iter()
        .map(|entry| {
            let parent = entry.get_as::<String>("researchatlas-crossref").ok();
            let extra = entry
                .get_as::<Vec<String>>("researchatlas-xdata")
                .unwrap_or_default();
            let dependencies = parent
                .iter()
                .chain(&extra)
                .filter_map(|key| flat.get(key).map(|row| row.key.as_str()))
                .collect();
            let bytes = entry
                .fields
                .values()
                .flatten()
                .map(|chunk| chunk.v.get().len() as u64 + 1)
                .sum();
            (entry.key.as_str(), (bytes, dependencies))
        })
        .collect();
    memo.clear();
    expanded = 0;
    for key in parents.keys() {
        expanded = expanded.saturating_add(bib_weight(key, &parents, &mut memo, &mut stack)?.0);
        if expanded > MAX_BYTES * 2 {
            return Err(format_error("BibTeX 继承元数据后超过可处理大小"));
        }
    }
    Ok(())
}

fn bib_weight<'a>(
    key: &'a str,
    graph: &BibGraph<'a>,
    memo: &mut HashMap<&'a str, (u64, usize)>,
    stack: &mut HashSet<&'a str>,
) -> Result<(u64, usize)> {
    let (bytes, depth) = if let Some(cached) = memo.get(key) {
        *cached
    } else if let Some((own, dependencies)) = graph.get(key) {
        if stack.len() >= 24 || !stack.insert(key) {
            return Err(format_error("BibTeX 字段引用存在循环或层级过深"));
        }
        let mut bytes = *own;
        let mut depth = 1;
        for dependency in dependencies {
            let (nested, levels) = bib_weight(dependency, graph, memo, stack)?;
            bytes = bytes.saturating_add(nested);
            depth = depth.max(levels + 1);
        }
        stack.remove(key);
        memo.insert(key, (bytes, depth));
        (bytes, depth)
    } else {
        (key.len() as u64 + 1, 0)
    };
    if depth + stack.len() > 24 || bytes > MAX_BYTES * 2 {
        return Err(format_error("BibTeX 字段引用层级过深或展开过大"));
    }
    Ok((bytes, depth))
}

fn parse_ris(input: &str) -> Result<Vec<Fields>> {
    let mut rows = Vec::new();
    let mut fields = Vec::<(&str, String)>::new();
    for (index, line) in input.lines().enumerate() {
        let tag_line = line.split_once('-').and_then(|(tag, value)| {
            let name = tag.trim_end();
            (tag.len() > name.len()
                && name.len() == 2
                && name
                    .bytes()
                    .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit()))
            .then_some((name, value.trim()))
        });
        match tag_line {
            Some(("TY", value)) if fields.is_empty() && !value.is_empty() => {
                fields.push(("TY", value.into()))
            }
            Some(("TY", _)) => {
                return Err(format_error(format!(
                    "RIS 第 {} 行的 TY 位置或类型无效",
                    index + 1
                )));
            }
            Some(("ER", _)) if !fields.is_empty() => {
                rows.push(ris_fields(&fields, rows.len() + 1)?);
                fields.clear();
            }
            Some((tag, value)) if !fields.is_empty() => fields.push((tag, value.into())),
            None if !fields.is_empty() && !line.is_empty() => {
                let value = &mut fields.last_mut().expect("RIS 记录已有字段").1;
                value.push('\n');
                value.push_str(line.trim());
            }
            _ if line.trim().is_empty() => {}
            _ => {
                return Err(format_error(format!(
                    "RIS 第 {} 行不在 TY 和 ER 之间",
                    index + 1
                )));
            }
        }
    }
    if !fields.is_empty() {
        return Err(format_error("RIS 最后一条文献缺少 ER 结束标记"));
    }
    Ok(rows)
}

fn ris_fields(fields: &[(&str, String)], index: usize) -> Result<Fields> {
    let all = |tag: &'static str| {
        fields
            .iter()
            .filter(move |(key, value)| *key == tag && !value.is_empty())
            .map(|(_, value)| value.clone())
    };
    let text = |tags: &[&'static str]| {
        tags.iter()
            .find_map(|tag| all(*tag).next())
            .unwrap_or_default()
    };
    let mut authors: Vec<_> = all("AU").collect();
    if authors.is_empty() {
        authors = all("A1").collect();
    }
    let type_name = text(&["TY"]);
    let kind = match type_name.to_ascii_uppercase().as_str() {
        "JOUR" | "EJOUR" | "JFULL" => "article",
        "CONF" | "CPAPER" => "conference",
        "BOOK" | "EBOOK" | "CHAP" | "ECHAP" | "EDBOOK" => "book",
        "UNPB" | "PREPRINT" => "preprint",
        "STAND" => "standard",
        "THES" => "thesis",
        "RPRT" => "report",
        _ => "other",
    };
    let accession = text(&["AN"]);
    Metadata {
        title: text(&["TI", "T1", "CT"]),
        kind,
        authors,
        year: publication_year(&text(&["PY", "Y1", "DA"])),
        venue: text(&["JO", "JF", "T2", "JA"]),
        publisher: text(&["PB"]),
        doi: text(&["DO"]),
        url: text(&["UR"]),
        abstract_text: text(&["AB", "N2"]),
        keywords: all("KW").collect(),
        isbn: if matches!(
            type_name.to_ascii_uppercase().as_str(),
            "BOOK" | "EBOOK" | "EDBOOK"
        ) {
            text(&["SN"])
        } else {
            String::new()
        },
        arxiv: accession
            .strip_prefix("arXiv:")
            .unwrap_or_default()
            .trim()
            .to_owned(),
    }
    .fields(&format!("RIS 第 {index} 条"))
}

fn record_text<'a>(record: &'a Record, key: &str) -> &'a str {
    record.fields.get(key).and_then(Value::as_str).unwrap_or("")
}

fn record_list<'a>(record: &'a Record, key: &str) -> impl Iterator<Item = &'a str> {
    record
        .fields
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn identifier<'a>(record: &'a Record, key: &str) -> &'a str {
    record
        .fields
        .get("identifiers")
        .and_then(|values| values.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn write_bibtex(output: &mut String, record: &Record) -> Result<()> {
    let kind = record_text(record, "type");
    let entry_type = match kind {
        "article" => EntryType::Article,
        "conference" => EntryType::InProceedings,
        "book" => EntryType::Book,
        "preprint" => EntryType::Unpublished,
        "standard" => EntryType::Manual,
        "thesis" => EntryType::PhdThesis,
        "report" => EntryType::TechReport,
        _ => EntryType::Misc,
    };
    let mut entry = Entry::new(format!("ra{}", record.id.simple()), entry_type);
    let year = record
        .fields
        .get("year")
        .and_then(Value::as_u64)
        .map(|year| format!("{year:04}"))
        .unwrap_or_default();
    let keywords = record_list(record, "keywords")
        .collect::<Vec<_>>()
        .join(", ");
    for (key, value) in [
        ("title", record.title()),
        ("year", &year),
        ("doi", record_text(record, "doi")),
        ("url", record_text(record, "url")),
        ("abstract", record_text(record, "abstract")),
        ("keywords", &keywords),
        ("isbn", identifier(record, "isbn")),
        ("eprint", identifier(record, "arxiv")),
        (
            "eprinttype",
            if identifier(record, "arxiv").is_empty() {
                ""
            } else {
                "arxiv"
            },
        ),
        ("type", if kind == "standard" { "standard" } else { "" }),
        (
            if kind == "conference" {
                "booktitle"
            } else {
                "journal"
            },
            record_text(record, "venue"),
        ),
        (
            if matches!(kind, "thesis" | "report") {
                "institution"
            } else {
                "publisher"
            },
            record_text(record, "publisher"),
        ),
    ] {
        if !value.trim().is_empty() {
            entry.set(
                key,
                vec![Spanned::detached(Chunk::Normal(value.to_owned()))],
            );
        }
    }
    let mut authors = Vec::new();
    for author in record_list(record, "authors").filter(|author| !author.trim().is_empty()) {
        if !authors.is_empty() {
            authors.push(Spanned::detached(Chunk::Normal(" and ".into())));
        }
        authors.push(Spanned::detached(Chunk::Verbatim(author.to_owned())));
    }
    if !authors.is_empty() {
        entry.set("author", authors);
    }
    output.push_str(
        &entry
            .to_bibtex_string()
            .map_err(|error| format_error(error.to_string()))?,
    );
    output.push_str("\n\n");
    Ok(())
}

fn write_ris(output: &mut String, record: &Record) {
    let kind = match record_text(record, "type") {
        "article" => "JOUR",
        "conference" => "CPAPER",
        "book" => "BOOK",
        "preprint" => "UNPB",
        "standard" => "STAND",
        "thesis" => "THES",
        "report" => "RPRT",
        _ => "GEN",
    };
    let year = record
        .fields
        .get("year")
        .and_then(Value::as_u64)
        .map(|year| format!("{year:04}"))
        .unwrap_or_default();
    let mut line = |tag: &str, value: &str| {
        let value = value.trim().replace(['\r', '\n'], " ");
        if !value.is_empty() {
            let _ = writeln!(output, "{tag}  - {value}\r");
        }
    };
    line("TY", kind);
    line("TI", record.title());
    for author in record_list(record, "authors") {
        line("AU", author);
    }
    for (tag, value) in [
        ("PY", year.as_str()),
        ("T2", record_text(record, "venue")),
        ("PB", record_text(record, "publisher")),
        ("DO", record_text(record, "doi")),
        ("UR", record_text(record, "url")),
        ("SN", identifier(record, "isbn")),
    ] {
        line(tag, value);
    }
    if let Some(arxiv) =
        (!identifier(record, "arxiv").is_empty()).then(|| identifier(record, "arxiv"))
    {
        line("AN", &format!("arXiv:{arxiv}"));
    }
    for keyword in record_list(record, "keywords") {
        line("KW", keyword);
    }
    let mut abstract_lines = record_text(record, "abstract").trim().lines();
    if let Some(first) = abstract_lines.next() {
        line("AB", first);
        for next in abstract_lines {
            let _ = writeln!(output, "      {}\r", next.trim());
        }
    }
    output.push_str("ER  - \r\n\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bibliography_dependency_validation_bounds_nested_references() {
        let cycle = HashMap::from([("one", (2, vec!["two"])), ("two", (3, vec!["one"]))]);
        let error =
            bib_weight("one", &cycle, &mut HashMap::new(), &mut HashSet::new()).unwrap_err();
        assert_eq!(error.code, "INVALID_BIBLIOGRAPHY");

        let expansion = HashMap::from([
            ("parent", (1, vec!["child", "child"])),
            ("child", (MAX_BYTES + 1, vec![])),
        ]);
        assert!(
            bib_weight(
                "parent",
                &expansion,
                &mut HashMap::new(),
                &mut HashSet::new()
            )
            .is_err()
        );
    }
}
