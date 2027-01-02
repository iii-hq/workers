//! How the functions are served: what reads a request, and under which of its
//! two ids each one answers.

use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use iii_renamed_functions::other_name;
use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::dashboard::functions::Home;
use crate::dashboard::refusal::{Refusal, bad_op};
use crate::dashboard::titles;

/// How a refusal's code begins, now and under an id of before.
const CODES: (&str, &str) = ("COCKPIT_", "HOME_");

/// Which ids are registered: the ones of now, or those of before, when the
/// worker was `home`. The apps and the chats that were told of no others go on
/// by these, with the codes that they know. Both lead to the same function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    Now,
    Before,
}

impl Names {
    fn id(self, function_id: &str) -> String {
        match self {
            Names::Now => function_id.to_string(),
            Names::Before => other_name(function_id).expect("a function that had another id"),
        }
    }

    /// An agent that looks for what it can do finds each function once.
    fn metadata(self, function_id: &str) -> Value {
        let mut metadata = titles::metadata(function_id);
        if self == Names::Before {
            metadata["internal"] = json!(true);
        }
        metadata
    }

    fn answer<T>(self, answer: Result<Wire<T>, Refusal>) -> Result<Wire<T>, Error> {
        let mut answer = answer.map_err(Error::from);
        if self == Names::Before {
            match &mut answer {
                Ok(Wire(said, _)) => {
                    let skipped = said.get_mut("skipped").and_then(Value::as_array_mut);
                    for op in skipped.into_iter().flatten() {
                        if let Some(Value::String(code)) = op.get_mut("code") {
                            *code = before(code);
                        }
                    }
                }
                Err(Error::Remote { code, .. }) => *code = before(code),
                Err(_) => {}
            }
        }
        answer
    }
}

fn before(code: &str) -> String {
    code.replacen(CODES.0, CODES.1, 1)
}

/// The code of now, of one that was stored before.
pub fn code_of_now(code: &str) -> String {
    code.replacen(CODES.1, CODES.0, 1)
}

/// What goes over the wire, as JSON, with the schema of `T`. A request is read
/// in the handler: one that does not parse is refused with what is wrong, in a
/// sentence.
struct Wire<T>(Value, PhantomData<T>);

impl<'de, T> Deserialize<'de> for Wire<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(|sent| Self(sent, PhantomData))
    }
}

impl<T> Serialize for Wire<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<T: JsonSchema> JsonSchema for Wire<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        T::schema_id()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        T::json_schema(generator)
    }

    fn is_referenceable() -> bool {
        T::is_referenceable()
    }
}

impl<T: DeserializeOwned> Wire<T> {
    fn read(self) -> Result<T, Refusal> {
        // `iii call` without a payload sends null.
        let sent = if self.0.is_null() { json!({}) } else { self.0 };
        serde_json::from_value(sent)
            .map_err(|wrong| bad_op(format!("this cannot be read: {wrong}")))
    }
}

/// Where the functions of this worker are registered.
#[derive(Clone, Copy)]
pub(crate) struct Served<'a> {
    pub iii: &'a IIIClient,
    pub home: &'a Arc<Home>,
    pub names: Names,
}

impl Served<'_> {
    pub fn function<Request, Reply, Work>(
        &self,
        function_id: &'static str,
        description: &'static str,
        work: impl Fn(Arc<Home>, Request) -> Work + Send + Sync + Clone + 'static,
    ) -> FunctionRef
    where
        Request: DeserializeOwned + JsonSchema + Send + 'static,
        Reply: Serialize + JsonSchema + Send + 'static,
        Work: Future<Output = Result<Reply, Refusal>> + Send + 'static,
    {
        self.at_once(function_id, description, move |home: Arc<Home>, request| {
            let work = work.clone();
            async move {
                home.gate.passed().await?;
                work(home, request).await
            }
        })
    }

    /// A function that is not of the Dashboard: it answers also while an older
    /// `home` has that, and without State.
    pub fn at_once<Request, Reply, Work>(
        &self,
        function_id: &'static str,
        description: impl Into<String>,
        work: impl Fn(Arc<Home>, Request) -> Work + Send + Sync + Clone + 'static,
    ) -> FunctionRef
    where
        Request: DeserializeOwned + JsonSchema + Send + 'static,
        Reply: Serialize + JsonSchema + Send + 'static,
        Work: Future<Output = Result<Reply, Refusal>> + Send + 'static,
    {
        let (home, names) = (self.home.clone(), self.names);
        self.iii.register_function(
            names.id(function_id),
            RegisterFunction::new_async(move |sent: Wire<Request>| {
                let (home, work) = (home.clone(), work.clone());
                async move {
                    let answer = async {
                        let reply = work(home, sent.read()?).await?;
                        Ok(Wire::<Reply>(json!(reply), PhantomData))
                    };
                    names.answer(answer.await)
                }
            })
            .description(description)
            .metadata(names.metadata(function_id)),
        )
    }

    /// One of this worker's events: a private function whose handler returns
    /// what it is called with, which is what its observers observe.
    pub fn event<Told>(&self, function_id: &'static str, description: &'static str) -> FunctionRef
    where
        Told: DeserializeOwned + Serialize + JsonSchema + Send + 'static,
    {
        self.iii.register_function(
            self.names.id(function_id),
            RegisterFunction::new(|event: Told| Ok::<_, Error>(event))
                .description(description)
                .metadata(self.names.metadata(function_id))
                .private(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dashboard::refusal::{STALE, UNKNOWN_WIDGET};

    fn said(names: Names, answer: Result<Value, Refusal>) -> Value {
        match names.answer(answer.map(|said| Wire::<()>(said, PhantomData))) {
            Ok(Wire(said, _)) => said,
            Err(Error::Remote { code, message, .. }) => json!([code, message]),
            Err(other) => panic!("{other}"),
        }
    }

    #[test]
    fn a_refusal_has_the_code_of_the_id_that_was_called() {
        let stale = || Err(Refusal::new(STALE, "COCKPIT_ stays in a sentence"));
        assert_eq!(
            said(Names::Now, stale()),
            json!(["COCKPIT_STALE", "COCKPIT_ stays in a sentence"])
        );
        assert_eq!(
            said(Names::Before, stale()),
            json!(["HOME_STALE", "COCKPIT_ stays in a sentence"])
        );

        let answer = json!({ "rev": 3, "skipped": [{ "index": 0, "code": UNKNOWN_WIDGET }] });
        assert_eq!(said(Names::Now, Ok(answer.clone())), answer);
        assert_eq!(
            said(Names::Before, Ok(answer)),
            json!({ "rev": 3, "skipped": [{ "index": 0, "code": "HOME_UNKNOWN_WIDGET" }] })
        );
        // Most answers have none.
        assert_eq!(said(Names::Before, Ok(json!(null))), json!(null));
    }
}
