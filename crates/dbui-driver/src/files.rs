//! Read selected files into an independent, disposable SQLite database.
//! All identifiers are quoted and every cell travels as a bound parameter.
mod json;

use calamine::{DataRef, Reader, SheetType, SheetVisible, Xlsx};
use dbui_domain::{ConnectionConfig, Driver, Environment};
use sqlx::{sqlite::SqliteConnectOptions, AssertSqlSafe, Connection, SqliteConnection};
use std::{
    collections::HashSet,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

const MAX_INPUT: usize = 32 * 1024 * 1024;
const MAX_CELLS: usize = 1_000_000;
const MAX_COLUMNS: usize = 512;
const MAX_SHEETS: usize = 64;
const TOO_LARGE: &str =
    "Open up to 32 MiB, 64 tables, 512 columns per table and one million cells at a time.";
const BAD_WORKBOOK: &str = "Cannot read this workbook. Choose an unencrypted Excel .xlsx file.";

pub struct LocalData {
    _directory: tempfile::TempDir,
    pub config: ConnectionConfig,
    pub first_table: String,
}

#[derive(Clone, Default)]
enum Cell {
    #[default]
    Empty,
    Text(String),
    Int(i64),
    Real(f64),
}

impl Cell {
    fn label(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Text(s) => s.trim().to_owned(),
            Self::Int(n) => n.to_string(),
            Self::Real(n) => n.to_string(),
        }
    }

    fn excel(raw: &DataRef<'_>) -> Self {
        match raw {
            DataRef::Empty => Self::Empty,
            DataRef::Bool(b) => Self::Int(i64::from(*b)),
            DataRef::Int(i) => Self::Int(*i),
            DataRef::Float(f) => Self::Real(*f),
            DataRef::String(s) | DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => {
                Self::Text(s.clone())
            }
            DataRef::SharedString(s) => Self::Text((*s).to_owned()),
            DataRef::DateTime(dt) if dt.is_datetime() => Self::Text(
                dt.as_datetime()
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| dt.to_string()),
            ),
            DataRef::DateTime(dt) => Self::Real(dt.as_f64()),
            DataRef::Error(e) => Self::Text(e.to_string()),
        }
    }
}

struct Sheet {
    name: String,
    width: usize,
    rows: Vec<Vec<Cell>>,
}

fn unique(raw: &str, fallback: &str, used: &mut HashSet<String>) -> String {
    let clean = raw.trim().replace(['\0', '\n', '\r'], " ");
    let mut name: String = if clean.is_empty() { fallback } else { &clean }
        .chars()
        .take(128)
        .collect();
    if name.to_ascii_lowercase().starts_with("sqlite_") {
        name.insert_str(0, "file_");
    }
    let base = name.clone();
    let mut i = 2;
    while !used.insert(name.to_ascii_lowercase()) {
        name = format!("{base}_{i}");
        i += 1;
    }
    name
}

#[derive(Default)]
struct Import {
    tables: Vec<Sheet>,
    names: HashSet<String>,
    input: usize,
    cells: usize,
    expanded: usize,
    text: usize,
}

impl Import {
    fn read(&mut self, path: &Path) -> Result<(), String> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "csv" | "tsv" | "xlsx" | "json" | "jsonl" | "ndjson"
        ) {
            return Err("Choose a CSV, TSV, Excel (.xlsx), JSON or JSON Lines file.".into());
        }
        if !path.is_file() {
            return Err("Choose a local data file.".into());
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|_| "Cannot open the selected file.")?
            .take((MAX_INPUT - self.input + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read the selected file.")?;
        self.input += bytes.len();
        if self.input > MAX_INPUT {
            return Err(TOO_LARGE.into());
        }
        if ext == "xlsx" {
            return self.workbook(bytes);
        }
        let raw = path.file_stem().and_then(|s| s.to_str()).unwrap_or("data");
        if matches!(ext.as_str(), "json" | "jsonl" | "ndjson") {
            let (rows, width) = json::read(&bytes, ext != "json", MAX_CELLS - self.cells)?;
            self.cells += rows.len() * width;
            return self.add(raw, rows, width);
        }
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(if ext == "tsv" { b'\t' } else { b',' })
            .has_headers(false)
            .from_reader(bytes.as_slice());
        let mut rows = Vec::new();
        for (n, row) in reader.records().enumerate() {
            let row = row.map_err(|_| {
                format!(
                    "Check UTF-8 encoding and field count at CSV record {}.",
                    n + 1
                )
            })?;
            self.account(row.len())?;
            rows.push(
                row.iter()
                    .map(|s| Cell::Text(s.to_owned()))
                    .collect::<Vec<_>>(),
            );
        }
        let width = rows.first().ok_or("The selected file is empty.")?.len();
        self.add(raw, rows, width)
    }

    fn account(&mut self, width: usize) -> Result<(), String> {
        if width > MAX_COLUMNS || width == 0 || self.cells + width > MAX_CELLS {
            return Err(TOO_LARGE.into());
        }
        self.cells += width;
        Ok(())
    }

    fn add(&mut self, name: &str, rows: Vec<Vec<Cell>>, width: usize) -> Result<(), String> {
        if self.tables.len() >= MAX_SHEETS {
            return Err(TOO_LARGE.into());
        }
        let name = unique(name, "data", &mut self.names);
        self.tables.push(Sheet { name, width, rows });
        Ok(())
    }

    fn workbook(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        let archive = zip::ZipArchive::new(Cursor::new(&bytes)).map_err(|_| BAD_WORKBOOK)?;
        let size = archive.decompressed_size().ok_or(TOO_LARGE)?;
        if size > (4 * MAX_INPUT - self.expanded) as u128 || archive.len() > 8192 {
            return Err(TOO_LARGE.into());
        }
        self.expanded += size as usize;
        drop(archive);
        let mut book = Xlsx::new(Cursor::new(bytes)).map_err(|_| BAD_WORKBOOK)?;
        let sheets = book
            .sheets_metadata()
            .iter()
            .filter(|s| s.typ == SheetType::WorkSheet && s.visible == SheetVisible::Visible)
            .map(|s| s.name.clone())
            .collect::<Vec<_>>();
        let start = self.tables.len();
        for name in sheets {
            let mut reader = book
                .worksheet_cells_reader(&name)
                .map_err(|_| BAD_WORKBOOK)?;
            let mut rows: Vec<Vec<Cell>> = Vec::new();
            let mut width = 0;
            let mut current = None;
            while let Some(cell) = reader.next_cell().map_err(|_| BAD_WORKBOOK)? {
                let (r, c) = cell.get_position();
                let c = c as usize;
                let v = Cell::excel(cell.get_value());
                if matches!(v, Cell::Empty) {
                    continue;
                }
                if let Cell::Text(s) = &v {
                    self.text = self.text.saturating_add(s.len());
                    if self.text > MAX_INPUT {
                        return Err(TOO_LARGE.into());
                    }
                }
                width = width.max(c + 1);
                if current != Some(r) {
                    rows.push(Vec::new());
                    current = Some(r);
                }
                // Sparse or inflated worksheet dimensions must not trigger
                // allocation of a rectangle the size of the whole sheet.
                if width > MAX_COLUMNS || rows.len() * width + self.cells > MAX_CELLS {
                    return Err(TOO_LARGE.into());
                }
                let row = rows.last_mut().unwrap();
                if row.len() <= c {
                    row.resize(c + 1, Cell::Empty);
                }
                row[c] = v;
            }
            if !rows.is_empty() {
                self.cells += rows.len() * width;
                self.add(&name, rows, width)?;
            }
        }
        if self.tables.len() == start {
            return Err("No non-empty visible worksheets in this workbook.".into());
        }
        Ok(())
    }
}

async fn write_sheet(db: &mut SqliteConnection, sheet: Sheet) -> Result<(), sqlx::Error> {
    let quote = |name: &str| Driver::Sqlite.quote_identifier(name);
    let table = quote(&sheet.name);
    let mut rows = sheet.rows.into_iter();
    let headers = rows.next().unwrap();
    let mut seen = HashSet::new();
    let names = (0..sheet.width)
        .map(|i| {
            let label = headers.get(i).map(Cell::label).unwrap_or_default();
            quote(&unique(&label, &format!("column_{}", i + 1), &mut seen))
        })
        .collect::<Vec<_>>()
        .join(", ");
    // No affinity lets native Excel numbers stay numbers and text IDs
    // retain leading zeroes even in the same column.
    sqlx::query(AssertSqlSafe(format!("CREATE TABLE {table} ({names})")))
        .execute(&mut *db)
        .await?;
    let placeholders = format!("({})", vec!["?"; sheet.width].join(","));
    let batch_size = (900 / sheet.width).min(256);
    while rows.len() > 0 {
        let n = rows.len().min(batch_size);
        let values = vec![placeholders.as_str(); n].join(",");
        let mut query = sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO {table} VALUES {values}"
        )));
        for mut row in rows.by_ref().take(n) {
            row.resize(sheet.width, Cell::Empty);
            for cell in row {
                query = match cell {
                    Cell::Empty => query.bind(Option::<String>::None),
                    Cell::Text(s) => query.bind(s),
                    Cell::Real(n) => query.bind(n),
                    Cell::Int(n) => query.bind(n),
                };
            }
        }
        query.execute(&mut *db).await?;
    }
    Ok(())
}

pub async fn open(paths: Vec<PathBuf>) -> Result<LocalData, String> {
    if paths.is_empty() || paths.len() > MAX_SHEETS {
        return Err(TOO_LARGE.into());
    }
    let title = if paths.len() == 1 {
        paths[0]
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    } else {
        format!("{} local files", paths.len())
    };
    let sheets = tokio::task::spawn_blocking(move || {
        let mut input = Import::default();
        for path in paths {
            input.read(&path)?;
        }
        Ok::<_, String>(input.tables)
    })
    .await
    .map_err(|_| "Could not read these files.")??;
    let first_table = sheets.first().ok_or("No data tables found.")?.name.clone();
    let mut builder = tempfile::Builder::new();
    builder.prefix("amberbeak-data-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder
        .tempdir()
        .map_err(|_| "Cannot create a private temporary folder.")?;
    let path = dir.path().join("data.sqlite");
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let mut db = SqliteConnection::connect_with(&options)
        .await
        .map_err(|_| "Cannot create a temporary database.")?;
    let mut tx = db
        .begin()
        .await
        .map_err(|_| "Cannot start loading the files.")?;
    for sheet in sheets {
        write_sheet(&mut tx, sheet)
            .await
            .map_err(|e| format!("Could not load local data. {e}"))?;
    }
    tx.commit()
        .await
        .map_err(|_| "Could not finish loading the data.")?;
    db.close()
        .await
        .map_err(|_| "Could not finish the temporary database.")?;
    let mut config = ConnectionConfig::new(Driver::Sqlite);
    config.name = title;
    config.database = path
        .to_str()
        .ok_or("Cannot open the temporary path.")?
        .to_string();
    config.read_only = true;
    config.environment = Environment::Local;
    Ok(LocalData {
        _directory: dir,
        config,
        first_table,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbui_domain::Value;
    use std::io::Write;

    fn workbook(path: &Path) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (file, body) in [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="매출" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>id</t></is></c><c r="C1" t="inlineStr"><is><t>amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>001</t></is></c><c r="C2"><f>10+2</f><v>12</v></c></row></sheetData></worksheet>"#,
            ),
        ] {
            zip.start_file(file, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[tokio::test]
    async fn local_files_join_csv_and_excel_and_never_modify_the_originals() {
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("names.csv");
        let input = "\u{feff}id,name,NAME,\n001,\"김,윤\",A,001\n002,\"new\nline\",B,\n";
        std::fs::write(&csv, input).unwrap();
        let book = dir.path().join("sales.xlsx");
        workbook(&book);
        let data = open(vec![csv.clone(), book.clone()]).await.unwrap();
        let tmp = data.config.database.clone();
        assert!(data.config.read_only);
        let db = crate::connect(&data.config).await.unwrap();
        let query = r#"SELECT n.name, n.name_2, n.column_4, s.column_2, sum(s.amount) FROM names n JOIN "매출" s ON n.id=s.id GROUP BY n.id"#;
        let result = db.execute(query).await.unwrap();
        let row = &result.rows().unwrap().rows[0];
        assert_eq!(row.0[0].to_text(), "김,윤");
        assert_eq!(row.0[1].to_text(), "A");
        assert_eq!(row.0[2].to_text(), "001");
        assert_eq!(row.0[3], Value::Null);
        assert_eq!(row.0[4], Value::Float(12.0));
        assert!(db.execute("DELETE FROM names").await.is_err());
        db.close().await;
        drop(data);
        assert!(!Path::new(&tmp).exists());
        assert_eq!(std::fs::read_to_string(csv).unwrap(), input);
        assert!(book.exists());
    }

    #[tokio::test]
    async fn local_files_reject_invalid_or_mixed_inputs_and_escape_identifiers() {
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("file; drop table x--.tsv");
        std::fs::write(&csv, "odd name\tfrom\n=2+2\tb\n").unwrap();
        let data = open(vec![csv.clone(), csv.clone()]).await.unwrap();
        let db = crate::connect(&data.config).await.unwrap();
        let r = db
            .execute(r#"select "odd name" from "file; drop table x--_2""#)
            .await
            .unwrap();
        assert_eq!(r.rows().unwrap().rows[0].0[0].to_text(), "=2+2");
        db.close().await;
        std::fs::write(&csv, "id\tx\n1\n").unwrap();
        assert!(open(vec![csv]).await.is_err());
        assert!(open(vec![dir.path().join("ignore.sql")]).await.is_err());
    }
}
