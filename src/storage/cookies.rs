use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{Connection, params};

use crate::storage::db;

const FILE: &str = "cookies.sqlite3";
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS cookies (
    name TEXT NOT NULL, path TEXT NOT NULL, value TEXT NOT NULL, expires REAL NOT NULL, http_only INTEGER NOT NULL, created INTEGER NOT NULL,
    PRIMARY KEY (name, path)) WITHOUT ROWID;";

#[derive(Clone, Debug, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub path: String,
    pub expires: Option<f64>,
    pub http_only: bool,
    created: u64,
    accessed: u64,
}

#[derive(Default)]
struct State {
    cookies: Vec<Cookie>,
    next: u64,
}

impl State {
    fn tick(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }

    fn evicted(&mut self, now: f64, by_script: bool) -> Vec<(String, String)> {
        let mut gone = Vec::new();
        if self.cookies.len() <= MAX_COOKIES {
            return gone;
        }
        self.cookies.retain(|c| {
            let expired = c.expires.is_some_and(|e| e <= now);
            if expired {
                gone.push((c.name.clone(), c.path.clone()));
            }
            !expired
        });
        while self.cookies.len() > MAX_COOKIES {
            let least_of = |http_only: bool| self.cookies.iter().enumerate().filter(|(_, c)| c.http_only == http_only).min_by_key(|(_, c)| c.accessed);
            let least = least_of(false).or_else(|| if by_script { None } else { least_of(true) }).map(|(at, _)| at);
            let Some(least) = least else { break };
            let cookie = self.cookies.remove(least);
            gone.push((cookie.name, cookie.path));
        }
        gone
    }
}

fn forget(conn: &Connection, gone: &[(String, String)]) -> rusqlite::Result<usize> {
    let mut forgotten = 0;
    for (name, path) in gone {
        forgotten += conn.execute("DELETE FROM cookies WHERE name = ?1 AND path = ?2", params![name, path])?;
    }
    Ok(forgotten)
}

pub struct CookieJar {
    state: Mutex<State>,
    db: Option<Mutex<Connection>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn path_matches(path: &str, cookie_path: &str) -> bool {
    path == cookie_path || (path.starts_with(cookie_path) && (cookie_path.ends_with('/') || path.as_bytes().get(cookie_path.len()) == Some(&b'/')))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Script,
    Http,
}

const MAX_NAME_AND_VALUE: usize = 4096;
const MAX_COOKIES: usize = 180;
const MAX_ATTRIBUTE_VALUE: usize = 1024;

#[derive(Debug, PartialEq)]
pub struct SetCookie {
    pub name: String,
    pub value: String,
    pub path: String,
    pub expires: Option<f64>,
    pub http_only: bool,
}

fn request_path(target: &str) -> &str {
    let end = target.find(['?', '#']).unwrap_or(target.len());
    &target[..end]
}

fn default_path(target: &str) -> String {
    let path = request_path(target);
    if !path.starts_with('/') {
        return "/".into();
    }
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(slash) => path[..slash].into(),
    }
}

fn is_whitespace(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn has_control(text: &str) -> bool {
    text.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
}

fn leading_digits(token: &str, min: usize, max: usize) -> Option<(u32, &str)> {
    let run = token.bytes().take_while(u8::is_ascii_digit).count();
    if run < min || run > max {
        return None;
    }
    Some((token[..run].parse().ok()?, &token[run..]))
}

fn clock(token: &str) -> Option<(u32, u32, u32)> {
    let (hour, rest) = leading_digits(token, 1, 2)?;
    let (minute, rest) = leading_digits(rest.strip_prefix(':')?, 1, 2)?;
    let (second, _) = leading_digits(rest.strip_prefix(':')?, 1, 2)?;
    Some((hour, minute, second))
}

fn month_of(token: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let head = token.get(..3)?;
    MONTHS.iter().position(|m| head.eq_ignore_ascii_case(m)).map(|i| i as u32 + 1)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

pub fn cookie_date(text: &str) -> Option<f64> {
    let delimiter = |c: char| matches!(c, '\t' | ' '..='/' | ';'..='@' | '['..='`' | '{'..='~');
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    for token in text.split(delimiter).filter(|token| !token.is_empty()) {
        if time.is_none()
            && let Some(found) = clock(token)
        {
            time = Some(found);
        } else if day.is_none()
            && let Some((found, _)) = leading_digits(token, 1, 2)
        {
            day = Some(found);
        } else if month.is_none()
            && let Some(found) = month_of(token)
        {
            month = Some(found);
        } else if year.is_none()
            && let Some((found, _)) = leading_digits(token, 2, 4)
        {
            year = Some(found);
        }
    }
    let ((hour, minute, second), day, month, year) = (time?, day?, month?, year?);
    let year = i64::from(match year {
        70..=99 => year + 1900,
        0..=69 => year + 2000,
        _ => year,
    });
    if year < 1601 || hour > 23 || minute > 59 || second > 59 || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + i64::from(hour * 3600 + minute * 60 + second);
    Some(seconds as f64 * 1000.0)
}

pub fn parse_set_cookie(line: &str, target: &str, now: f64) -> Option<SetCookie> {
    if has_control(line) {
        return None;
    }
    let mut parts = line.split(';');
    let pair = parts.next().unwrap_or_default();
    let (name, value) = match pair.find('=') {
        Some(eq) => (pair[..eq].trim_matches(is_whitespace), pair[eq + 1..].trim_matches(is_whitespace)),
        None => ("", pair.trim_matches(is_whitespace)),
    };
    if (name.is_empty() && value.is_empty()) || name.len() + value.len() > MAX_NAME_AND_VALUE {
        return None;
    }
    let (mut path, mut expires, mut max_age, mut http_only) = (None, None, None, false);
    for attribute in parts {
        let (key, value) = match attribute.find('=') {
            Some(eq) => (attribute[..eq].trim_matches(is_whitespace), attribute[eq + 1..].trim_matches(is_whitespace)),
            None => (attribute.trim_matches(is_whitespace), ""),
        };
        if value.len() > MAX_ATTRIBUTE_VALUE {
            continue;
        }
        if key.eq_ignore_ascii_case("path") {
            path = value.starts_with('/').then(|| value.to_owned());
        } else if key.eq_ignore_ascii_case("expires") {
            if let Some(date) = cookie_date(value) {
                expires = Some(date);
            }
        } else if key.eq_ignore_ascii_case("max-age") {
            let digits = value.strip_prefix('-').unwrap_or(value);
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                let negative = value.starts_with('-');
                let seconds = digits.parse::<f64>().unwrap_or(f64::MAX);
                max_age = Some(if negative || seconds == 0.0 { 0.0 } else { now + seconds * 1000.0 });
            }
        } else if key.eq_ignore_ascii_case("httponly") {
            http_only = true;
        }
    }
    Some(SetCookie { name: name.into(), value: value.into(), path: path.unwrap_or_else(|| default_path(target)), expires: max_age.or(expires), http_only })
}

pub struct NewCookie<'a> {
    pub name: &'a str,
    pub value: &'a str,
    pub path: &'a str,
    pub expires: Option<f64>,
    pub http_only: bool,
    pub from_script: bool,
}

impl CookieJar {
    pub fn open(dir: Option<&Path>, now: f64) -> Arc<CookieJar> {
        let db = dir.and_then(|dir| db::open(&dir.join(FILE), SCHEMA));
        let mut state = State::default();
        if let Some(conn) = &db {
            _ = conn.execute("DELETE FROM cookies WHERE expires <= ?1", params![now]);
            let loaded = conn.prepare("SELECT name, path, value, expires, http_only FROM cookies ORDER BY created").and_then(|mut q| {
                q.query_map([], |row| {
                    Ok(Cookie {
                        name: row.get(0)?,
                        path: row.get(1)?,
                        value: row.get(2)?,
                        expires: Some(row.get(3)?),
                        http_only: row.get(4)?,
                        created: 0,
                        accessed: 0,
                    })
                })
                .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            });
            match loaded {
                Ok(cookies) => {
                    for mut cookie in cookies {
                        cookie.created = state.tick();
                        cookie.accessed = cookie.created;
                        state.cookies.push(cookie);
                    }
                }
                Err(e) => log::warn!("storage: cookies unreadable ({e}); starting without them"),
            }
            let gone = state.evicted(now, false);
            if let Err(e) = forget(conn, &gone) {
                log::warn!("storage: cookies past the jar's {MAX_COOKIES} were not removed from disk: {e}");
            }
        }
        Arc::new(CookieJar { state: Mutex::new(state), db: db.map(Mutex::new) })
    }

    pub fn set(&self, cookie: NewCookie, now: f64) {
        let mut state = lock(&self.state);
        let at = state.cookies.iter().position(|c| c.name == cookie.name && c.path == cookie.path);
        if cookie.from_script && (cookie.http_only || at.is_some_and(|i| state.cookies[i].http_only)) {
            return;
        }
        if cookie.expires.is_some_and(|e| e <= now) {
            if let Some(i) = at {
                state.cookies.remove(i);
            }
            self.write(|conn| conn.execute("DELETE FROM cookies WHERE name = ?1 AND path = ?2", params![cookie.name, cookie.path]));
            return;
        }
        let accessed = state.tick();
        let created = match at {
            Some(i) => state.cookies.remove(i).created,
            None => accessed,
        };
        let entry = Cookie {
            name: cookie.name.into(),
            value: cookie.value.into(),
            path: cookie.path.into(),
            expires: cookie.expires,
            http_only: cookie.http_only,
            created,
            accessed,
        };
        match entry.expires {
            Some(expires) => self.write(|conn| {
                conn.execute(
                    "INSERT OR REPLACE INTO cookies (name, path, value, expires, http_only, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![entry.name, entry.path, entry.value, expires, entry.http_only, created as i64],
                )
            }),
            None => self.write(|conn| conn.execute("DELETE FROM cookies WHERE name = ?1 AND path = ?2", params![entry.name, entry.path])),
        }
        let at = state.cookies.iter().position(|c| c.created > created).unwrap_or(state.cookies.len());
        state.cookies.insert(at, entry);
        let gone = state.evicted(now, cookie.from_script);
        if !gone.is_empty() {
            self.write(|conn| forget(conn, &gone));
        }
    }

    pub fn matching(&self, path: &str, script: bool, now: f64) -> Vec<(String, String)> {
        let mut state = lock(&self.state);
        let expired: Vec<(String, String)> =
            state.cookies.iter().filter(|c| c.expires.is_some_and(|e| e <= now)).map(|c| (c.name.clone(), c.path.clone())).collect();
        if !expired.is_empty() {
            state.cookies.retain(|c| !c.expires.is_some_and(|e| e <= now));
            self.write(|conn| conn.execute("DELETE FROM cookies WHERE expires <= ?1", params![now]));
        }
        let tick = state.tick();
        let mut out: Vec<&mut Cookie> = state.cookies.iter_mut().filter(|c| !(script && c.http_only) && path_matches(path, &c.path)).collect();
        for cookie in &mut out {
            cookie.accessed = tick;
        }
        out.sort_by(|a, b| b.path.len().cmp(&a.path.len()).then(a.created.cmp(&b.created)));
        out.into_iter().map(|c| (c.name.clone(), c.value.clone())).collect()
    }

    pub fn store(&self, line: &str, target: &str, access: Access, now: f64) {
        let Some(cookie) = parse_set_cookie(line, target, now) else { return };
        let new = NewCookie {
            name: &cookie.name,
            value: &cookie.value,
            path: &cookie.path,
            expires: cookie.expires,
            http_only: cookie.http_only,
            from_script: access == Access::Script,
        };
        self.set(new, now);
    }

    pub fn header(&self, target: &str, access: Access, now: f64) -> String {
        let path = match request_path(target) {
            "" => "/",
            path => path,
        };
        let pairs = self.matching(path, access == Access::Script, now);
        pairs.into_iter().map(|(name, value)| if name.is_empty() { value } else { format!("{name}={value}") }).collect::<Vec<_>>().join("; ")
    }

    fn write(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<usize>) {
        if let Some(db) = &self.db
            && let Err(e) = f(&lock(db))
        {
            log::warn!("storage: a cookie change was not written: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::testing::TempDir;

    fn cookie<'a>(name: &'a str, value: &'a str, path: &'a str, expires: Option<f64>) -> NewCookie<'a> {
        NewCookie { name, value, path, expires, http_only: false, from_script: false }
    }

    #[test]
    fn persistent_cookies_survive_and_session_cookies_do_not() {
        let dir = TempDir::new("cookies");
        {
            let jar = CookieJar::open(Some(&dir.0), 1000.0);
            jar.set(cookie("kept", "1", "/", Some(5000.0)), 1000.0);
            jar.set(cookie("session", "2", "/", None), 1000.0);
            jar.set(cookie("deep", "3", "/a/b", Some(5000.0)), 1000.0);
            jar.set(NewCookie { http_only: true, ..cookie("secret", "4", "/", Some(5000.0)) }, 1000.0);
            jar.set(NewCookie { from_script: true, ..cookie("secret", "overwritten", "/", Some(5000.0)) }, 1000.0);
            assert_eq!(
                jar.matching("/a/b/c", false, 1000.0),
                vec![("deep".into(), "3".into()), ("kept".into(), "1".into()), ("session".into(), "2".into()), ("secret".into(), "4".into())]
            );
            assert_eq!(jar.matching("/a/bc", true, 1000.0), vec![("kept".into(), "1".into()), ("session".into(), "2".into())]);
        }
        let jar = CookieJar::open(Some(&dir.0), 2000.0);
        assert_eq!(jar.matching("/", false, 2000.0), vec![("kept".into(), "1".into()), ("secret".into(), "4".into())]);
        jar.set(cookie("kept", "", "/", Some(0.0)), 2000.0);
        assert_eq!(jar.matching("/", false, 6000.0), vec![]);
        drop(jar);
        assert!(CookieJar::open(Some(&dir.0), 2000.0).matching("/", false, 2000.0).iter().all(|(name, _)| name != "kept"));
    }

    #[test]
    fn cookie_dates_follow_the_cookie_date_algorithm() {
        let at = |text: &str| cookie_date(text);
        assert_eq!(at("Wed, 21 Oct 2015 07:28:00 GMT"), Some(1_445_412_480_000.0));
        assert_eq!(at("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0.0));
        assert_eq!(at("Sunday, 06-Nov-94 08:49:37 GMT"), Some(784_111_777_000.0));
        assert_eq!(at("Sun Nov  6 08:49:37 1994"), Some(784_111_777_000.0));
        assert_eq!(at("29 Feb 2024 12:00:00"), Some(1_709_208_000_000.0));
        assert_eq!(at("29 Feb 2023 12:00:00"), None, "no such day");
        assert_eq!(at("21 Oct 2015 24:00:00"), None);
        assert_eq!(at("21 Oct 1600 00:00:00"), None);
        assert_eq!(at("21 Oct 2015"), None, "no time");
        assert_eq!(at("not a date"), None);
    }

    #[test]
    fn set_cookie_lines_parse_as_rfc_6265_says() {
        let now = 1_000_000.0;
        let parsed = parse_set_cookie(" sid = abc ; Path=/app; HttpOnly; Max-Age=60; Expires=Thu, 01 Jan 1970 00:00:00 GMT", "/x?y", now);
        assert_eq!(
            parsed,
            Some(SetCookie { name: "sid".into(), value: "abc".into(), path: "/app".into(), expires: Some(now + 60_000.0), http_only: true }),
            "Max-Age wins over Expires"
        );
        let defaulted = parse_set_cookie("a=1; Path=relative", "/docs/page.html?q=1", now).expect("parsed");
        assert_eq!((defaulted.path.as_str(), defaulted.expires, defaulted.http_only), ("/docs", None, false));
        assert_eq!(parse_set_cookie("a=1", "/", now).map(|c| c.path), Some("/".into()));
        assert_eq!(parse_set_cookie("a=1; Max-Age=-5", "/", now).map(|c| c.expires), Some(Some(0.0)));
        assert_eq!(parse_set_cookie("a=1; Max-Age=1x", "/", now).map(|c| c.expires), Some(None), "an invalid Max-Age is ignored");
        assert_eq!(parse_set_cookie("bare", "/", now).map(|c| (c.name, c.value)), Some((String::new(), "bare".into())));
        assert_eq!(parse_set_cookie("=", "/", now), None);
        assert_eq!(parse_set_cookie("a=1\nb", "/", now), None, "control characters void the line");
        assert_eq!(parse_set_cookie(&format!("a={}", "x".repeat(4096)), "/", now), None);
    }

    #[test]
    fn a_full_jar_evicts_the_cookie_used_longest_ago_and_forgets_it_on_disk() {
        let dir = TempDir::new("cookie-cap");
        let count = |header: String| header.split("; ").filter(|pair| !pair.is_empty()).count();
        {
            let jar = CookieJar::open(Some(&dir.0), 0.0);
            jar.store("first=0; Path=/a; Max-Age=1000", "/", Access::Http, 0.0);
            for i in 1..180 {
                jar.store(&format!("c{i}=1; Path=/b; Max-Age=1000"), "/", Access::Http, 0.0);
            }
            assert_eq!(jar.header("/a", Access::Http, 0.0), "first=0", "reading it uses it");
            jar.store("last=1; Path=/b; Max-Age=1000", "/", Access::Http, 0.0);
            let b = jar.header("/b", Access::Http, 0.0);
            assert!(!b.split("; ").any(|pair| pair == "c1=1"), "the cookie used longest ago goes: {b}");
            assert!(b.ends_with("last=1") && count(b) == 179, "the jar holds 180");
            assert_eq!(jar.header("/a", Access::Http, 0.0), "first=0");
        }
        let jar = CookieJar::open(Some(&dir.0), 0.0);
        assert_eq!(count(jar.header("/b", Access::Http, 0.0)) + count(jar.header("/a", Access::Http, 0.0)), 180, "nor does it come back");
        drop(jar);
        let conn = Connection::open(dir.0.join(FILE)).unwrap();
        for i in 0..50 {
            conn.execute(
                "INSERT INTO cookies (name, path, value, expires, http_only, created) VALUES (?1, '/c', '1', 1000.0, 0, ?2)",
                params![format!("old{i}"), 1000 + i],
            )
            .unwrap();
        }
        drop(conn);
        let jar = CookieJar::open(Some(&dir.0), 0.0);
        let held = ["/a", "/b", "/c"].iter().map(|path| count(jar.header(path, Access::Http, 0.0))).sum::<usize>();
        assert_eq!(held, 180, "a jar saved fuller than the cap is trimmed when it opens");
    }

    #[test]
    fn a_script_flooding_the_jar_never_pushes_out_an_http_only_cookie() {
        let jar = CookieJar::open(None, 0.0);
        jar.store("sid=secret; Path=/; HttpOnly", "/login", Access::Http, 0.0);
        jar.store("theme=dark; Path=/", "/login", Access::Http, 0.0);
        for i in 0..1000 {
            jar.store(&format!("flood{i}=1"), "/", Access::Script, 0.0);
        }
        let sent = jar.header("/", Access::Http, 0.0);
        assert!(sent.starts_with("sid=secret; "), "the session cookie still goes on requests: {}", &sent[..sent.len().min(80)]);
        assert_eq!(sent.split("; ").count(), 180, "the jar stays at its cap");
        assert!(sent.contains("flood999=1") && !sent.contains("flood0=1"), "the script's own cookies make room for each other");
        let jar = CookieJar::open(None, 0.0);
        for i in 0..180 {
            jar.store(&format!("h{i}=1; HttpOnly"), "/", Access::Http, 0.0);
        }
        jar.store("late=1", "/", Access::Script, 0.0);
        let sent = jar.header("/", Access::Http, 0.0);
        assert!(!sent.contains("late=1") && sent.contains("h0=1"), "a script's cookie that only an HttpOnly one could make room for is refused");
        for i in 0..1000 {
            jar.store(&format!("set{i}=1; HttpOnly"), "/", Access::Http, 0.0);
        }
        let sent = jar.header("/", Access::Http, 0.0);
        assert_eq!(sent.split("; ").count(), 180, "a Set-Cookie flood stays bounded too");
        assert!(sent.contains("set999=1") && !sent.contains("h0=1"));
    }

    #[test]
    fn scripts_neither_see_nor_set_http_only_cookies() {
        let jar = CookieJar::open(None, 0.0);
        jar.store("sid=secret; Path=/; HttpOnly", "/login", Access::Http, 0.0);
        jar.store("theme=dark; Path=/", "/login", Access::Http, 0.0);
        jar.store("sid=stolen", "/", Access::Script, 0.0);
        jar.store("forged=1; HttpOnly", "/", Access::Script, 0.0);
        jar.store("lang=zh", "/", Access::Script, 0.0);
        assert_eq!(jar.header("/page?x#y", Access::Script, 0.0), "theme=dark; lang=zh");
        assert_eq!(jar.header("/page", Access::Http, 0.0), "sid=secret; theme=dark; lang=zh");
        jar.store("theme=; Max-Age=0", "/", Access::Script, 0.0);
        assert_eq!(jar.header("", Access::Http, 0.0), "sid=secret; lang=zh");
    }
}
