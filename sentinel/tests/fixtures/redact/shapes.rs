//! The shapes a secret is met in, most of them from a review that tried them
//! against the redactor. Every value is made up.

pub const S: &str = "S3cr3tV4lue9xQ";

/// `user:S3cr3tV4lue9xQ` the way basic credentials travel.
pub const ENCODED: &str = "TM2NyM3RWNGx1ZTl4UQ";

pub type Shapes = Vec<(&'static str, String)>;

/// Hidden, wherever they are met.
pub fn hidden() -> Shapes {
    vec![
        ("env db", format!("DB_PASSWORD={S}")),
        ("aws", format!("AWS_SECRET_ACCESS_KEY={S}")),
        ("json access", format!("{{\"access_token\":\"{S}\"}}")),
        ("refresh", format!("refresh_token={S}&x=1")),
        ("session token", format!("SESSION_TOKEN={S}")),
        ("cookie", format!("Cookie: session={S}; theme=dark")),
        ("stripe", concat!("sk_live_", "S3cr3tV4lue9xQ").into()),
        (
            "google",
            concat!("AIza", "S3cr3tV4lue9xQabcdefghijk").into(),
        ),
        (
            "ghpat",
            concat!("github_pat_", "11AAAS3cr3tV4lue9xQ_abcdef").into(),
        ),
        (
            "slack hook",
            format!("POST https://hooks.slack.com/services/T00/B00/{S} 404"),
        ),
        (
            "basic",
            "Authorization: Basic dXNlcjpTM2NyM3RWNGx1ZTl4UQ==".into(),
        ),
        (
            "basic nopad",
            "Authorization: Basic dXNlcjpTM2NyM3RWNGx1ZTl4UQ".into(),
        ),
        ("two words", format!("password: \"two {S}\"")),
        ("cli flag eq", format!("mysql --password={S} -h db")),
        (
            "url query sig",
            format!("https://acct.blob.core.windows.net/c/f?sv=2022&sig={S}%3D"),
        ),
        (
            "pg dsn kv",
            format!("host=db user=app password={S} dbname=x"),
        ),
        (
            "pg dsn quoted",
            format!("password='{S} with space' host=db"),
        ),
        (
            "ado",
            format!("Server=db;User Id=app;Password={S};Encrypt=yes"),
        ),
        (
            "ado pw semicolon",
            format!("Server=db;Uid=app;Pwd=\"{S};more{S}\";"),
        ),
        (
            "mongodb",
            format!("mongodb+srv://app:{S}@c0.example.net/db"),
        ),
        ("mongo at in pw", format!("postgres://app:p@{S}@db/x")),
        ("redis nouser", format!("redis://:{S}@cache:6379")),
        ("url slash pw", format!("postgres://app:ab/{S}@db/x")),
        (
            "anthropic",
            concat!("sk-ant-", "api03-S3cr3tV4lue9xQ").into(),
        ),
        (
            "pem cut",
            format!("-----BEGIN PRIVATE KEY-----\n{S}{S}\n{S}"),
        ),
        (
            "pem escaped",
            format!(
                "{{\"private_key\":\"-----BEGIN PRIVATE KEY-----\\n{S}\\n-----END PRIVATE KEY-----\\n\"}}"
            ),
        ),
        (
            "openssh pem",
            format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{S}\n-----END OPENSSH PRIVATE KEY-----"),
        ),
        (
            "pgp",
            format!(
                "-----BEGIN PGP PRIVATE KEY BLOCK-----\n{S}\n-----END PGP PRIVATE KEY BLOCK-----"
            ),
        ),
        ("x-api-key", format!("x-api-key: {S}")),
        (
            "header map debug",
            format!("{{\"authorization\": \"Token {S}\"}}"),
        ),
        ("py dict", format!("{{'password': '{S}', 'user': 'a'}}")),
        (
            "rust debug",
            format!("Config {{ user: \"a\", password: \"{S}\", port: 1 }}"),
        ),
        (
            "rust debug some",
            format!("Config {{ api_key: Some(\"{S}\") }}"),
        ),
        ("go struct", format!("&{{User:a Password:{S} Port:1}}")),
        (
            "java tostring",
            format!("Credentials[user=a, password={S}]"),
        ),
        ("ruby", format!("{{:password=>\"{S}\"}}")),
        ("yaml", format!("password: {S}\nuser: a")),
        ("yaml next line", format!("password:\n  {S}\n")),
        ("json spaced", format!("\"password\" : \"{S}\"")),
        ("json escaped", format!("{{\\\"password\\\":\\\"{S}\\\"}}")),
        (
            "json twice",
            format!("{{\\\\\\\"password\\\\\\\":\\\\\\\"{S}\\\\\\\"}}"),
        ),
        ("set-cookie", format!("Set-Cookie: sid={S}; HttpOnly")),
        ("cookie two", format!("Cookie: a=1; sid={S}")),
        ("camel", format!("clientSecret={S}")),
        ("comma pw", format!("password=ab,{S}")),
        ("amp pw", format!("password=ab&{S}")),
        (
            "uuid key",
            "api_key: 3f2a6f0e-1111-4222-8333-444455556666".into(),
        ),
        ("npmrc", format!("//registry.npmjs.org/:_authToken={S}")),
        ("pass", format!("DB_PASS={S}")),
        ("bearer lower json", format!("\"auth\":\"bearer {S}\"")),
        ("salt/key", format!("ENCRYPTION_KEY={S}")),
        ("secret_key_base", format!("SECRET_KEY_BASE={S}")),
    ]
}

/// Not hidden: the redactor is a list, and these are not on it. One that
/// becomes hidden moves up.
pub fn not_hidden() -> Shapes {
    vec![
        ("cli flag", format!("mysql --password {S} -h db")),
        ("cli -p", format!("mysql -uroot -p{S} db")),
        ("curl -u", format!("curl -u admin:{S} https://api.example")),
        (
            "url query key",
            format!("GET https://maps.example/api?key={S} 403"),
        ),
        ("url query code", format!("/callback?code={S}&state=abc")),
        ("otp", "Your verification code is 482913".into()),
        (
            "twilio",
            concat!("TWILIO_AUTH=SK", "0123456789abcdef0123456789abcdef").into(),
        ),
        (
            "sendgrid",
            concat!(
                "SG.",
                "S3cr3tV4lue9xQabcde.S3cr3tV4lue9xQabcdefghijklmnopqrstuvwxyz0123456"
            )
            .into(),
        ),
        (
            "telegram bot",
            concat!(
                "https://api.telegram.org/bot123456789:",
                "AAS3cr3tV4lue9xQabcdefghijklmnopqrs/sendMessage"
            )
            .into(),
        ),
        (
            "mailgun",
            concat!("key-", "S3cr3tV4lue9xQabcdef0123456789").into(),
        ),
        (
            "digitalocean",
            concat!("dop_v1_", "S3cr3tV4lue9xQabcdef").into(),
        ),
        (
            "shopify",
            concat!("shpat_", "S3cr3tV4lue9xQabcdef0123456789").into(),
        ),
        ("rust secret", format!("Secret(\"{S}\")")),
        ("yaml block", format!("password: |\n  {S}\n")),
        ("array", format!("\"passwords\":[\"{S}\",\"b{S}\"]")),
        ("nested", format!("\"secret\":{{\"value\":\"{S}\"}}")),
        ("urlenc", format!("password%3D{S}")),
        ("urlenc json", format!("%22password%22%3A%22{S}%22")),
        ("form multi", format!("name=\"password\"\r\n\r\n{S}\r\n--b")),
        ("sql", format!("ALTER USER app PASSWORD '{S}'")),
        ("sql ident", format!("CREATE USER app IDENTIFIED BY '{S}'")),
        ("prose is", format!("the password is {S}")),
        ("prose for", format!("invalid password '{S}' for user a")),
        ("prose token", format!("invalid token {S}")),
        ("netrc", format!("machine x login a password {S}")),
        ("passcode", format!("passcode={S}")),
        ("pin/otp name", "otp=482913".into()),
        ("auth", format!("X-Auth: {S}")),
        ("zero width", format!("pass\u{200b}word={S}")),
        ("fullwidth eq", format!("password＝{S}")),
        ("tab", format!("password\t{S}")),
        ("arrow", format!("password -> {S}")),
    ]
}
