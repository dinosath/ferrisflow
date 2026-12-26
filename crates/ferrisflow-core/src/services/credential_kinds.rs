//! The typed schemas a credential can have. Clients draw their forms from these, so a new kind
//! needs no UI change, and the server uses the same list to validate what it stores.

use serde::{Deserialize, Serialize};

/// How a field is entered.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Text,
    Number,
    Url,
    /// One of `options`.
    Choice,
}

/// One field of a credential kind.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct FieldSpec {
    pub name: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
    /// Sealed at rest and never sent back to a client.
    pub secret: bool,
    pub required: bool,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub help: Option<String>,
    /// Kept by the server (a token's expiry), not entered by a person.
    #[serde(default)]
    pub internal: bool,
}

/// A kind of credential and its fields.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct KindSpec {
    pub id: String,
    pub label: String,
    pub summary: String,
    /// The field a workflow gets for the bare credential name, as `$secrets.<name>`.
    pub primary: String,
    pub fields: Vec<FieldSpec>,
    /// A server or store workflows connect to; Settings lists these under Connections.
    #[serde(default)]
    pub connection: bool,
}

impl KindSpec {
    pub fn field(&self, name: &str) -> Option<&FieldSpec> {
        self.fields.iter().find(|field| field.name == name)
    }
}

fn field(name: &str, label: &str, kind: FieldType) -> FieldSpec {
    FieldSpec {
        name: name.into(),
        label: label.into(),
        kind,
        secret: false,
        required: false,
        default: None,
        options: Vec::new(),
        help: None,
        internal: false,
    }
}

impl FieldSpec {
    fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
    fn required(mut self) -> Self {
        self.required = true;
        self
    }
    fn default(mut self, value: &str) -> Self {
        self.default = Some(value.into());
        self
    }
    fn options(mut self, options: &[&str]) -> Self {
        self.options = options.iter().map(|option| (*option).to_owned()).collect();
        self
    }
    fn help(mut self, help: &str) -> Self {
        self.help = Some(help.into());
        self
    }
    fn internal(mut self) -> Self {
        self.internal = true;
        self
    }
}

/// Every kind a credential can have.
pub fn kinds() -> Vec<KindSpec> {
    use FieldType::{Choice, Number, Text, Url};
    vec![
        KindSpec {
            id: "api_key".into(),
            label: "API key".into(),
            summary: "A key sent in a header or the query string.".into(),
            primary: "key".into(),
            connection: false,
            fields: vec![
                field("key", "Key", Text).secret().required(),
                field("name", "Header or parameter name", Text).default("X-API-Key"),
                field("placement", "Send it in", Choice).options(&["header", "query"]).default("header"),
            ],
        },
        KindSpec {
            id: "bearer".into(),
            label: "Bearer token".into(),
            summary: "A token sent as `Authorization: Bearer …`.".into(),
            primary: "token".into(),
            connection: false,
            fields: vec![field("token", "Token", Text).secret().required()],
        },
        KindSpec {
            id: "basic".into(),
            label: "Basic auth".into(),
            summary: "A user name and password.".into(),
            primary: "password".into(),
            connection: false,
            fields: vec![
                field("username", "User name", Text).required(),
                field("password", "Password", Text).secret().required(),
            ],
        },
        KindSpec {
            id: "oauth2".into(),
            label: "OAuth 2".into(),
            summary: "Access tokens that are renewed for you before they expire.".into(),
            primary: "access_token".into(),
            connection: false,
            fields: vec![
                field("grant", "Grant", Choice)
                    .options(&["client_credentials", "refresh_token"])
                    .default("client_credentials")
                    .help("Use refresh token when a person already authorised the app."),
                field("token_url", "Token URL", Url).required(),
                field("client_id", "Client id", Text).required(),
                field("client_secret", "Client secret", Text).secret(),
                field("scope", "Scope", Text).help("Space-separated, if the provider needs it."),
                field("refresh_token", "Refresh token", Text)
                    .secret()
                    .help("Needed for the refresh token grant."),
                field("access_token", "Access token", Text)
                    .secret()
                    .help("Optional. Filled in and renewed automatically."),
                field("expires_at", "Expires at", Text).internal(),
            ],
        },
        KindSpec {
            id: "smtp".into(),
            label: "SMTP".into(),
            summary: "A mail server to send email through.".into(),
            primary: "password".into(),
            connection: true,
            fields: vec![
                field("host", "Host", Text).required(),
                field("port", "Port", Number).default("587").required(),
                field("security", "Security", Choice).options(&["starttls", "tls", "none"]).default("starttls"),
                field("username", "User name", Text),
                field("password", "Password", Text).secret(),
                field("from", "From address", Text),
            ],
        },
        KindSpec {
            id: "database".into(),
            label: "Database".into(),
            summary: "A connection to a database. Workflows also get it as one URL.".into(),
            primary: "url".into(),
            connection: true,
            fields: vec![
                field("engine", "Engine", Choice).options(&["postgres", "mysql", "sqlite"]).default("postgres").required(),
                field("host", "Host", Text),
                field("port", "Port", Number),
                field("database", "Database or file", Text).required(),
                field("username", "User name", Text),
                field("password", "Password", Text).secret(),
            ],
        },
        KindSpec {
            id: "redis".into(),
            label: "Redis".into(),
            summary: "A Redis server.".into(),
            primary: "password".into(),
            connection: true,
            fields: vec![
                field("host", "Host", Text).required(),
                field("port", "Port", Number).default("6379"),
                field("username", "User name", Text),
                field("password", "Password", Text).secret(),
                field("database", "Database number", Text),
            ],
        },
        KindSpec {
            id: "kafka".into(),
            label: "Kafka".into(),
            summary: "A Kafka cluster. Workflows read it through `$secrets`; there is no Kafka node yet.".into(),
            primary: "brokers".into(),
            connection: true,
            fields: vec![
                field("brokers", "Brokers", Text).required().help("host:port, separated by commas."),
                field("security", "Security", Choice)
                    .options(&["plaintext", "ssl", "sasl_plaintext", "sasl_ssl"])
                    .default("plaintext"),
                field("username", "User name", Text),
                field("password", "Password", Text).secret(),
            ],
        },
        KindSpec {
            id: "mongodb".into(),
            label: "MongoDB".into(),
            summary: "A MongoDB server.".into(),
            primary: "connection_string".into(),
            connection: true,
            fields: vec![
                field("connection_string", "Connection string", Text).secret().required(),
                field("database", "Database", Text),
            ],
        },
    ]
}

/// One kind by id.
pub fn kind(id: &str) -> Option<KindSpec> {
    kinds().into_iter().find(|kind| kind.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_names_a_primary_field_that_exists_or_is_derived() {
        for kind in kinds() {
            // The database URL is built from its parts rather than typed in.
            if kind.id != "database" {
                assert!(kind.field(&kind.primary).is_some(), "{} has no field {}", kind.id, kind.primary);
            }
            assert!(!kind.fields.is_empty());
        }
    }

    #[test]
    fn field_names_are_unique_and_choices_have_options() {
        for kind in kinds() {
            let mut names = kind.fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), kind.fields.len(), "{} repeats a field", kind.id);
            for field in &kind.fields {
                assert_eq!(field.kind == FieldType::Choice, !field.options.is_empty(), "{}.{}", kind.id, field.name);
                if let Some(default) = &field.default
                    && field.kind == FieldType::Choice
                {
                    assert!(field.options.contains(default));
                }
            }
        }
    }

    #[test]
    fn the_secret_fields_are_the_ones_a_person_would_hide() {
        let secrets = |id: &str| {
            kind(id).unwrap().fields.into_iter().filter(|field| field.secret).map(|field| field.name).collect::<Vec<_>>()
        };
        assert_eq!(secrets("api_key"), ["key"]);
        assert_eq!(secrets("bearer"), ["token"]);
        assert_eq!(secrets("basic"), ["password"]);
        assert_eq!(secrets("oauth2"), ["client_secret", "refresh_token", "access_token"]);
        assert_eq!(secrets("smtp"), ["password"]);
        assert_eq!(secrets("database"), ["password"]);
    }
}
