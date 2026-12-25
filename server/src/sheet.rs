//! Tables as comma-separated text, the way spreadsheets write and read them, and ZIP files
//! that are written while they are being sent.

use std::io::{self, BufWriter, Write};

use axum::{
    body::{Body, Bytes},
    http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use futures_util::{
    Stream, StreamExt, TryStreamExt,
    stream::{self, BoxStream},
};
use tokio::sync::mpsc;
use zip::{ZipWriter, write::SimpleFileOptions};

use crate::{
    error::{ApiError, ApiResult, bad},
    store::percent_encode,
};

/// Tells spreadsheets that the text is UTF-8. Excel shows other letters wrong without it.
const MARK: char = '\u{feff}';

/// Whether a spreadsheet would run a text as a formula.
fn is_formula(text: &str) -> bool {
    text.starts_with(['=', '+', '-', '@', '\t', '\r']) && text.parse::<f64>().is_err()
}

/// One line of a table. A text that a spreadsheet would run gets an apostrophe in front, as
/// people type it there themselves. `plain` takes it off again.
pub fn line<T: AsRef<str>>(cells: impl IntoIterator<Item = T>) -> String {
    let mut line = String::new();
    for (at, cell) in cells.into_iter().enumerate() {
        let cell = cell.as_ref();
        if at > 0 {
            line.push(',');
        }
        let guard = if is_formula(cell) || cell.strip_prefix('\'').is_some_and(is_formula) {
            "'"
        } else {
            ""
        };
        if cell.contains(['"', ',', ';', '\n', '\r']) || cell.trim() != cell {
            line.push_str(&format!("\"{guard}{}\"", cell.replace('"', "\"\"")));
        } else {
            line.push_str(guard);
            line.push_str(cell);
        }
    }
    line.push_str("\r\n");
    line
}

/// A cell as it was before `line` made it safe.
pub fn plain(cell: &str) -> &str {
    cell.strip_prefix('\'')
        .filter(|rest| is_formula(rest) || rest.strip_prefix('\'').is_some_and(is_formula))
        .unwrap_or(cell)
}

/// Reads a table. The first row names the columns.
pub fn read(text: &str) -> ApiResult<(Vec<String>, Vec<Vec<String>>)> {
    let text = text.trim_start_matches(MARK);
    let first = text.lines().next().unwrap_or_default();
    // Some versions of Excel write semicolons instead.
    let count = |c| first.matches(c).count();
    let comma = [';', '\t']
        .into_iter()
        .find(|c| count(*c) > count(','))
        .unwrap_or(',');
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(comma as u8)
        .flexible(true)
        .has_headers(false)
        .from_reader(text.as_bytes());
    let mut rows = Vec::new();
    for row in reader.records() {
        let row = row.map_err(|e| bad(format!("The table can't be read: {e}.")))?;
        let cells: Vec<String> = row.iter().map(|cell| plain(cell).to_owned()).collect();
        if cells.iter().any(|cell| !cell.trim().is_empty()) {
            rows.push(cells);
        }
    }
    if rows.len() < 2 {
        return Err(bad(
            "The table needs a row with names and at least one below it.",
        ));
    }
    let head = rows.remove(0);
    Ok((head, rows))
}

/// A table that is read from the database while it is being sent.
pub struct Table {
    text: BoxStream<'static, ApiResult<String>>,
}

impl Table {
    /// `lines` were made with `line`. A row of the list can come to several of them.
    pub fn new<T: AsRef<str>>(
        head: impl IntoIterator<Item = T>,
        lines: impl Stream<Item = ApiResult<String>> + Send + 'static,
    ) -> Self {
        let head = format!("{MARK}{}", line(head));
        // Sent in larger pieces, as each comes at a cost.
        let lines = lines.chunks(200).map(|some| some.into_iter().collect());
        let text = stream::once(async { Ok(head) }).chain(lines).boxed();
        Self { text }
    }

    /// The whole table at once, for a short one.
    pub async fn text(self) -> ApiResult<String> {
        self.text.try_collect().await
    }

    pub fn download(self, name: &str) -> Response {
        let text = self.text.map_err(logged);
        saved(name, "text/csv; charset=utf-8", Body::from_stream(text))
    }
}

/// Notes what went wrong halfway. The download breaks off, so nobody takes it for complete.
fn logged(error: ApiError) -> io::Error {
    tracing::error!(?error, "an export stopped halfway");
    io::Error::other("stopped")
}

fn saved(name: &str, kind: &str, body: Body) -> Response {
    let name = format!("attachment; filename*=UTF-8''{}", percent_encode(name));
    let headers = [
        (CONTENT_TYPE, kind.to_owned()),
        (CONTENT_DISPOSITION, name),
        (CACHE_CONTROL, "no-store".to_owned()),
    ];
    (headers, body).into_response()
}

enum Part {
    File(String),
    Contents(Bytes),
    End,
}

/// A ZIP file on its way out. It is packed on a thread of its own and never held in memory.
pub struct Archive {
    parts: mpsc::Sender<Part>,
}

impl Archive {
    /// Sends what `fill` puts in. If that fails, so does the download.
    pub fn download<F>(name: &str, fill: impl FnOnce(Self) -> F) -> Response
    where
        F: Future<Output = ApiResult<Self>> + Send + 'static,
    {
        let (parts, incoming) = mpsc::channel(8);
        let (outgoing, body) = mpsc::channel(8);
        tokio::task::spawn_blocking(move || pack(incoming, outgoing));
        let filling = fill(Self { parts });
        tokio::spawn(async move {
            match filling.await {
                // If this does not arrive, the other side is gone already.
                Ok(archive) => drop(archive.parts.send(Part::End).await),
                Err(error) => drop(logged(error)),
            }
        });
        let body = stream::unfold(body, async |mut body| {
            body.recv().await.map(|part| (part, body))
        });
        // It can be asked for more after the end, such as by what compresses answers.
        saved(name, "application/zip", Body::from_stream(body.fuse()))
    }

    async fn send(&self, part: Part) -> ApiResult<()> {
        let gone = |_| ApiError::Internal("nobody waits for the export any more".into());
        self.parts.send(part).await.map_err(gone)
    }

    pub async fn add<T, E>(
        &self,
        name: String,
        contents: impl Stream<Item = Result<T, E>>,
    ) -> ApiResult<()>
    where
        T: Into<Bytes>,
        E: Into<ApiError>,
    {
        self.send(Part::File(name)).await?;
        let mut contents = std::pin::pin!(contents);
        while let Some(some) = contents.next().await {
            let some = some.map_err(Into::into)?;
            self.send(Part::Contents(some.into())).await?;
        }
        Ok(())
    }

    pub async fn add_table(&self, name: &str, table: Table) -> ApiResult<()> {
        self.add(name.to_owned(), table.text).await
    }
}

/// Passes on what is written to whoever downloads it.
struct Outlet(mpsc::Sender<io::Result<Bytes>>);

impl Write for Outlet {
    fn write(&mut self, some: &[u8]) -> io::Result<usize> {
        let sent = self.0.blocking_send(Ok(Bytes::copy_from_slice(some)));
        sent.map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(some.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn pack(mut parts: mpsc::Receiver<Part>, out: mpsc::Sender<io::Result<Bytes>>) {
    let mut write = || -> io::Result<bool> {
        let outlet = BufWriter::with_capacity(64 * 1024, Outlet(out.clone()));
        let mut zip = ZipWriter::new_stream(outlet);
        while let Some(part) = parts.blocking_recv() {
            match part {
                // Sizes are not known ahead, and one file may be over 4 GB.
                Part::File(name) => {
                    zip.start_file(name, SimpleFileOptions::default().large_file(true))?;
                }
                Part::Contents(some) => zip.write_all(&some)?,
                Part::End => {
                    zip.finish()?.flush()?;
                    return Ok(true);
                }
            }
        }
        // Whoever filled it gave up.
        Ok(false)
    };
    if !matches!(write(), Ok(true)) {
        // Breaks the download off, instead of ending it as if all was well.
        let _ = out.blocking_send(Err(io::Error::other("stopped")));
    }
}

/// A title as the name of a file that every system can hold.
pub fn file_name(title: &str) -> String {
    let safe = |c: char| match c {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
        c if c.is_control() => '-',
        c => c,
    };
    let name: String = title.chars().map(safe).take(100).collect();
    let name = name.trim_matches([' ', '.']);
    let stem = name.split('.').next().unwrap_or_default().to_uppercase();
    // Windows keeps these names for devices.
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")));
    match name {
        "" => "Untitled".into(),
        name if device => format!("{name}_"),
        name => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_survive_the_way_there_and_back() {
        let row = [
            "plain",
            "a,b",
            "say \"hi\"",
            "two\nlines",
            " spaced ",
            "=1+1",
            "-5",
            "- a point",
            "'=x",
            "'quoted'",
            "",
        ];
        let text = format!("{MARK}{}{}", line(["a"; 11]), line(row));
        assert!(text.contains("'=1+1") && text.contains(",-5,") && text.contains("'- a point"));
        assert_eq!(read(&text).unwrap().1, [row.map(str::to_owned).to_vec()]);
        assert_eq!(read("a;b,c;d\n1;2,3;4").unwrap().0, ["a", "b,c", "d"]);
        assert!(read("only,names").is_err());
    }

    #[test]
    fn titles_become_names_of_files() {
        assert_eq!(file_name("How to: build/run?"), "How to- build-run-");
        assert_eq!(file_name("../.."), "-");
        assert_eq!(file_name(" . "), "Untitled");
        assert_eq!(file_name("nul"), "nul_");
        assert_eq!(file_name("Com1.txt"), "Com1.txt_");
        assert_eq!(file_name("Ünïcode ✓"), "Ünïcode ✓");
    }
}
