//! Sends email, when the server has been told how to. Without that everything still works,
//! only that links have to be passed on by hand.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures_util::TryStreamExt;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{
        Mailbox, MultiPart,
        header::{Header, HeaderName, HeaderValue},
    },
};
use mongodb::bson::{DateTime, doc, oid::ObjectId};

use crate::{
    AppState,
    auth::{digest, new_token},
    config::Config,
    db::{MAIL_STOPS, Op, USERS},
    error::{ApiResult, bad},
    legal::Legal,
    models::{MailToken, Notification, Purpose, Reason, User},
};

/// Someone who is looking at the page anyway does not need an email about it.
const LEAVE_BE: Duration = Duration::from_secs(5 * 60);
const ROUND: Duration = Duration::from_secs(60);

enum Way {
    Off,
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
    /// For tests: keeps what would have been sent.
    Kept(Mutex<Vec<Letter>>),
}

#[derive(Clone, Debug)]
pub struct Letter {
    pub to: String,
    pub subject: String,
    pub text: String,
    html: String,
    /// Address that ends such emails, for the button that mail programs show.
    pub stop: Option<String>,
}

pub struct Mailer {
    way: Way,
    from: String,
    /// Says at the end of every email who sends it.
    foot: String,
    /// Address of this server, for links.
    pub base: String,
}

/// Lets mail programs offer to unsubscribe, with one click (RFC 8058).
#[derive(Clone)]
struct Unsubscribe(String);
#[derive(Clone)]
struct OneClick;

type Unreadable = Box<dyn std::error::Error + Send + Sync>;

impl Header for Unsubscribe {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("List-Unsubscribe")
    }
    fn parse(text: &str) -> Result<Self, Unreadable> {
        Ok(Self(text.trim_matches(['<', '>']).into()))
    }
    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), format!("<{}>", self.0))
    }
}

impl Header for OneClick {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("List-Unsubscribe-Post")
    }
    fn parse(_: &str) -> Result<Self, Unreadable> {
        Ok(Self)
    }
    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), "List-Unsubscribe=One-Click".into())
    }
}

impl Mailer {
    pub fn new(config: &Config, legal: Option<&Legal>) -> Result<Self, String> {
        let way = match config.smtp_url.as_deref() {
            None => Way::Off,
            Some("test:") => Way::Kept(Mutex::default()),
            Some(url) => {
                let smtp = AsyncSmtpTransport::<Tokio1Executor>::from_url(url);
                let smtp = smtp.map_err(|e| format!("SLIPWAY_SMTP_URL is not right: {e}"))?;
                Way::Smtp(smtp.timeout(Some(Duration::from_secs(20))).build())
            }
        };
        if matches!(way, Way::Smtp(_)) {
            let from: Result<Mailbox, _> = config.mail_from.parse();
            from.map_err(|e| format!("SLIPWAY_MAIL_FROM is not right: {e}"))?;
        }
        Ok(Self {
            way,
            from: config.mail_from.clone(),
            foot: legal.map_or_else(
                || "Slipway".into(),
                |legal| format!("Slipway, run by {}, {}", legal.name, legal.address),
            ),
            base: config.base_url.clone(),
        })
    }

    pub fn is_on(&self) -> bool {
        !matches!(self.way, Way::Off)
    }

    /// What was sent so far. For tests.
    pub fn kept(&self) -> Vec<Letter> {
        match &self.way {
            Way::Kept(letters) => letters
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            _ => vec![],
        }
    }

    async fn deliver(&self, letter: &Letter) -> Result<(), String> {
        match &self.way {
            Way::Off => Ok(()),
            Way::Kept(letters) => {
                letters
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(letter.clone());
                Ok(())
            }
            Way::Smtp(smtp) => {
                let from: Mailbox = self.from.parse().map_err(|e| format!("{e}"))?;
                let to: Mailbox = letter.to.parse().map_err(|e| format!("{e}"))?;
                let body =
                    MultiPart::alternative_plain_html(letter.text.clone(), letter.html.clone());
                let mut message = Message::builder()
                    .from(from)
                    .to(to)
                    .subject(&letter.subject);
                if let Some(stop) = &letter.stop {
                    message = message.header(Unsubscribe(stop.clone())).header(OneClick);
                }
                let message = message.multipart(body).map_err(|e| e.to_string())?;
                smtp.send(message)
                    .await
                    .map(drop)
                    .map_err(|e| e.to_string())
            }
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Writes a letter as plain text and as a simple page.
fn letter(to: &str, subject: &str, lines: &[String], button: Option<(&str, &str)>) -> Letter {
    let mut text = lines.join("\n\n");
    let mut html: String = lines
        .iter()
        .map(|line| format!("<p>{}</p>", escape(line).replace('\n', "<br>")))
        .collect();
    if let Some((label, link)) = button {
        text.push_str(&format!("\n\n{label}:\n{link}"));
        html.push_str(&format!(
            "<p><a href=\"{}\" style=\"display:inline-block;padding:10px 18px;\
             border-radius:999px;background:#0f766e;color:#fff;text-decoration:none\">{}</a></p>",
            escape(link),
            escape(label),
        ));
    }
    Letter {
        to: to.to_owned(),
        // A line break in a subject could smuggle in other headers.
        subject: subject.replace(['\r', '\n'], " "),
        text,
        html,
        stop: None,
    }
}

/// Adds who sends it and, if there is a way to end such emails, the link for that.
fn finished(mut letter: Letter, foot: &str, page: Option<&str>) -> Letter {
    letter.text.push_str(&format!("\n\n{foot}\n"));
    let mut foot = escape(foot);
    if let Some(page) = page {
        letter
            .text
            .push_str(&format!("No more of these emails:\n{page}\n"));
        let link = escape(page);
        foot.push_str(&format!(
            "<br><a href=\"{link}\" style=\"color:#666\">No more of these emails</a>"
        ));
    }
    letter.html = format!(
        "<div style=\"font-family:system-ui,sans-serif;font-size:15px;line-height:1.5;\
         color:#111;max-width:34rem\">{}<p style=\"color:#666;font-size:13px\">{foot}</p></div>",
        letter.html
    );
    letter
}

/// Where a token for ending emails belongs, so that no other secret can be used as one.
const STOPPING: &str = "emails to this address";

/// Whether someone asked for no more emails to an address.
async fn is_stopped(state: &AppState, address: &str) -> ApiResult<bool> {
    let this = doc! { "_id": digest(address) };
    Ok(state.db.mail_stops().find_one(this).await?.is_some())
}

/// Ends news and invitations by email for whoever holds the link from one of them.
pub async fn stop(state: &AppState, token: &str) -> ApiResult<()> {
    let wrong = || bad("This link is not complete. Open it from the email again.");
    let sealed = hex::decode(token).map_err(|_| wrong())?;
    let address = state.vault.unlock(&sealed, STOPPING).map_err(|_| wrong())?;
    let id = digest(&address);
    let stop = doc! { "_id": &id, "at": DateTime::now() };
    let off = doc! { "$set": { "mail_me": false } };
    let ops = [
        Op::DeleteMany(MAIL_STOPS, doc! { "_id": &id }),
        Op::Insert(MAIL_STOPS, stop),
        Op::UpdateMany(USERS, doc! { "email": address }, off),
    ];
    state.db.write_all(&ops).await
}

/// Forgets that an address wanted no emails, when its owner wants them again.
pub async fn resume(state: &AppState, address: &str) -> ApiResult<()> {
    let this = doc! { "_id": digest(address) };
    state.db.mail_stops().delete_one(this).await?;
    Ok(())
}

/// As `send`, for emails that people can do without. They come with a way to end them.
fn send_optional(state: &AppState, mut letter: Letter) -> ApiResult<()> {
    let token = hex::encode(state.vault.lock(&letter.to, STOPPING)?);
    let page = format!("{}/stop-mail/{token}", state.mail.base);
    letter.stop = Some(format!("{}/api/mail/stop/{token}", state.mail.base));
    let letter = finished(letter, &state.mail.foot, Some(&page));
    send_finished(&state.mail, letter);
    Ok(())
}

fn send(mailer: &Arc<Mailer>, letter: Letter) {
    send_finished(mailer, finished(letter, &mailer.foot, None));
}

/// Sends in the background and tries a few times. Whoever caused it does not wait.
fn send_finished(mailer: &Arc<Mailer>, letter: Letter) {
    let mailer = mailer.clone();
    tokio::spawn(async move {
        for wait in [2, 15, 60, 0] {
            match mailer.deliver(&letter).await {
                Ok(()) => return,
                Err(error) => tracing::warn!(%error, "an email was not sent"),
            }
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
        tracing::error!(subject = %letter.subject, "gave up on an email");
    });
}

/// Makes a link that proves whoever opens it gets mail at an address.
pub async fn link(state: &AppState, user: &User, purpose: Purpose) -> ApiResult<String> {
    let (page, hours) = match purpose {
        Purpose::Reset => ("reset", 1),
        Purpose::Confirm => ("confirm", 72),
    };
    let token = new_token();
    let expires = DateTime::now().timestamp_millis() + hours * 60 * 60 * 1000;
    state
        .db
        .mail_tokens()
        .insert_one(MailToken {
            id: digest(&token),
            user_id: user.id,
            email: user.email.clone(),
            purpose,
            expires_at: DateTime::from_millis(expires),
        })
        .await?;
    Ok(format!("{}/{page}/{token}", state.mail.base))
}

pub async fn send_reset(state: &AppState, user: &User) -> ApiResult<()> {
    let link = link(state, user, Purpose::Reset).await?;
    let lines = [
        format!("Hello {},", user.name),
        "Someone asked to set a new password for your account. If that was not you, ignore this \
         email and nothing changes. The link works for one hour."
            .into(),
    ];
    let letter = letter(
        &user.email,
        "Set a new password",
        &lines,
        Some(("Set a new password", &link)),
    );
    send(&state.mail, letter);
    Ok(())
}

pub async fn send_confirmation(state: &AppState, user: &User) -> ApiResult<()> {
    let link = link(state, user, Purpose::Confirm).await?;
    let lines = [
        format!("Hello {},", user.name),
        "Please confirm that this is your email address.".into(),
    ];
    let letter = letter(
        &user.email,
        "Confirm your email address",
        &lines,
        Some(("Confirm", &link)),
    );
    send(&state.mail, letter);
    Ok(())
}

/// A name that someone chose, for an email to someone who does not know them. Mail programs
/// make links out of what looks like an address, which would be an open door for spam.
fn tame(name: &str) -> String {
    let mut tame = String::new();
    let mut letters = name.chars().filter(|c| !c.is_control()).peekable();
    while let Some(c) = letters.next() {
        match c {
            '/' | '\\' | '@' => tame.push(' '),
            c => tame.push(c),
        }
        if c == '.' && letters.peek().is_some_and(|next| next.is_alphanumeric()) {
            tame.push(' ');
        }
    }
    tame
}

/// Emails an invitation, unless the address wants none. Says whether it did.
pub async fn send_invitation(
    state: &AppState,
    to: &str,
    from: &str,
    org: &str,
    token: &str,
) -> ApiResult<bool> {
    if is_stopped(state, to).await? {
        return Ok(false);
    }
    let link = format!("{}/join/{token}", state.mail.base);
    let (from, org) = (tame(from), tame(org));
    let lines = [
        format!("{from} invited you to join {org} on Slipway."),
        "The invitation is only for this email address, and works for 7 days. If you don't know \
         them, ignore this email. Nothing happens then."
            .into(),
    ];
    let subject = format!("{from} invited you to {org}");
    let letter = letter(to, &subject, &lines, Some(("Accept the invitation", &link)));
    send_optional(state, letter)?;
    Ok(true)
}

/// Says that an account is gone, in case it was not its owner who deleted it.
pub fn send_farewell(state: &AppState, user: &User) {
    if !state.mail.is_on() || !user.verified {
        return;
    }
    let lines = [
        format!("Hello {},", user.name),
        "Your account was deleted, and your details with it. If that was not you, answer this \
         email or write to whoever runs this server."
            .into(),
    ];
    let letter = letter(&user.email, "Your account was deleted", &lines, None);
    send(&state.mail, letter);
}

fn sentence(n: &Notification) -> String {
    let what = match n.reason {
        Reason::Assigned => "assigned this to you",
        Reason::Mentioned => "mentioned you",
        Reason::Commented => "commented",
        Reason::Moved => "moved this",
        Reason::Review => "asked you to review",
        Reason::Approved => "approved your pull request",
        Reason::Waiting => "is waiting for changes",
        Reason::Merged => "merged this",
        Reason::Closed => "closed this",
        Reason::Failed => "did not pass",
        Reason::Approval => "wait for your approval",
    };
    let key = n.path.split('/').next_back().unwrap_or_default();
    let name = n
        .label
        .clone()
        .unwrap_or_else(|| format!("{key}-{}", n.number));
    let detail = n
        .detail
        .as_deref()
        .map(|text| format!("\n{text}"))
        .unwrap_or_default();
    format!("{} {what}: {name} {}{detail}", n.actor_name, n.title)
}

/// Now and then emails people what they have not seen. One email holds everything at once.
pub async fn watch(state: AppState) {
    while state.mail.is_on() {
        tokio::time::sleep(ROUND).await;
        if let Err(error) = send_news(&state, LEAVE_BE).await {
            tracing::error!(?error, "could not send notifications by email");
        }
    }
}

pub async fn send_news(state: &AppState, leave_be: Duration) -> ApiResult<()> {
    let db = &state.db;
    let now = DateTime::now().timestamp_millis();
    let before = DateTime::from_millis(now - leave_be.as_millis() as i64);
    let day_ago = DateTime::from_millis(now - 24 * 60 * 60 * 1000);
    let filter = doc! {
        "read": false, "mailed": { "$ne": true },
        "created_at": { "$lte": before, "$gte": day_ago },
    };
    let news = db
        .notifications()
        .find(filter)
        .sort(doc! { "_id": 1 })
        .limit(2000)
        .await?;
    let news: Vec<Notification> = news.try_collect().await?;
    let mut by_person: HashMap<ObjectId, Vec<Notification>> = HashMap::new();
    for notification in news {
        by_person
            .entry(notification.user_id)
            .or_default()
            .push(notification);
    }
    for (person, news) in by_person {
        let ids: Vec<ObjectId> = news.iter().map(|n| n.id).collect();
        // Marked first: better to miss one email than to send it again every minute.
        let these = doc! { "_id": { "$in": ids }, "mailed": { "$ne": true } };
        let mark = doc! { "$set": { "mailed": true } };
        let marked = db.notifications().update_many(these, mark).await?;
        let Some(user) = db.users().find_one(doc! { "_id": person }).await? else {
            continue;
        };
        if marked.modified_count == 0 || !user.verified || !user.mail_me {
            continue;
        }
        let subject = match &news[..] {
            [one] => sentence(one)
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(150)
                .collect(),
            many => format!("{} things happened", many.len()),
        };
        let mut lines: Vec<String> = news.iter().take(20).map(sentence).collect();
        if news.len() > 20 {
            lines.push(format!("And {} more.", news.len() - 20));
        }
        let first = &news[0];
        let place = first.path.replacen('/', "/p/", 1);
        let page = first
            .link
            .clone()
            .unwrap_or_else(|| format!("board?item={}", first.number));
        let link = match news.len() {
            1 => format!("{}/o/{place}/{page}", state.mail.base),
            _ => state.mail.base.clone(),
        };
        let button = Some(("Open in Slipway", link.as_str()));
        send_optional(state, letter(&user.email, &subject, &lines, button))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{letter, tame};

    #[test]
    fn letters_cannot_be_abused() {
        let lines = ["<script>x</script>".to_owned()];
        let letter = letter(
            "a@b.c",
            "Hi\r\nBcc: all@b.c",
            &lines,
            Some(("Go", "http://x/?a=\"b")),
        );
        assert_eq!(letter.subject, "Hi  Bcc: all@b.c");
        assert!(letter.html.contains("&lt;script&gt;") && letter.html.contains("a=&quot;b"));
        assert!(letter.text.contains("Go:\nhttp://x/?a=\"b"));
        // Nothing that a mail program would turn into a link.
        assert_eq!(
            tame("Win at https://evil.com/x"),
            "Win at https:  evil. com x"
        );
        assert_eq!(tame("J. R. Smith Jr."), "J. R. Smith Jr.");
    }
}
