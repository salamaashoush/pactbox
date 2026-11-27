//! A module's callable surface in the compact form generated client code
//! carries (`docs/plans/js-layer.md` section 3.3), and the code and message
//! data of a call through it. Arguments travel as message data and the
//! code only reads them, so no value is ever written into code.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fmt::Write as _;

use kda_pact_value::json::{Json, string};
use kda_pact_value::{
  Field, ModRef, ModuleName, NamespaceName, PactValue, PrimType, QualifiedName, Schema, Text, Type,
};

use crate::SigCapability;

#[derive(Clone, Debug)]
pub struct ModuleDescriptor {
  pub name: Text,
  pub namespace: DescribedNamespace,
  pub interface: bool,
  pub implements: Vec<ModuleName>,
  /// By Pact name.
  pub functions: BTreeMap<Text, Described>,
  pub pacts: BTreeMap<Text, Described>,
  pub capabilities: BTreeMap<Text, Described>,
  /// The constants defined by a literal, by Pact name.
  pub constants: BTreeMap<Text, PactValue>,
}

/// A function, defpact or capability.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Described {
  /// The name generated code gives it.
  pub js: Text,
  /// Each parameter's type, `None` where nothing fixes one.
  pub params: Vec<Option<Type>>,
  pub result: Option<Type>,
  /// A capability whose acquisition emits an event.
  pub event: bool,
  /// A managed capability's managed parameter.
  pub managed: Option<u32>,
  /// A defpact's steps, whether each has a rollback.
  pub steps: Vec<bool>,
}

/// Where a module's namespace comes from when a call is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DescribedNamespace {
  /// The root namespace.
  Root,
  /// The same namespace on every network.
  Fixed(Text),
  /// A home namespace each network binds to its own (a project's, or a
  /// package's declared one).
  Bound(Text),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DescriptorError {
  Malformed(String),
  NoMember {
    module: String,
    member: String,
  },
  Arity {
    member: String,
    expected: usize,
    given: usize,
  },
  /// The network has no binding for a home namespace.
  Unbound(String),
  /// An interface's member called without the module that implements it.
  NoImplementation(String),
}

impl fmt::Display for DescriptorError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Malformed(why) => write!(f, "not a module descriptor: {why}"),
      Self::NoMember { module, member } => write!(f, "{module} has no {member}"),
      Self::Arity {
        member,
        expected,
        given,
      } => write!(f, "{member} takes {expected} arguments, given {given}"),
      Self::Unbound(home) => write!(f, "the network binds no namespace for `{home}`"),
      Self::NoImplementation(m) => write!(f, "{m} is an interface: call it through a module that implements it"),
    }
  }
}

impl std::error::Error for DescriptorError {}

/// An `exec` call: its code and the message data it reads, each argument
/// under its key (`a0`, `a1`, ...).
#[derive(Clone, Debug)]
pub struct Call {
  pub code: String,
  pub data: Vec<(Text, PactValue)>,
}

impl ModuleDescriptor {
  /// The module's full name on a network whose home namespaces are bound
  /// by `bindings` (home namespace to the network's namespace).
  ///
  /// # Errors
  ///
  /// A bound namespace the network does not bind.
  pub fn module_name(&self, bindings: &BTreeMap<String, String>) -> Result<ModuleName, DescriptorError> {
    let namespace = match &self.namespace {
      DescribedNamespace::Root => None,
      DescribedNamespace::Fixed(ns) => Some(ns.clone()),
      DescribedNamespace::Bound(home) => Some(Text::from(
        bindings
          .get(&**home)
          .ok_or_else(|| DescriptorError::Unbound(home.to_string()))?
          .as_str(),
      )),
    };
    Ok(ModuleName::new(self.name.clone(), namespace.map(NamespaceName)))
  }

  /// A concrete module reference on a network whose home namespaces are
  /// bound by `bindings`: both the module's own namespace and any bound
  /// interface it implements are resolved.
  ///
  /// # Errors
  ///
  /// A bound namespace the network does not bind.
  pub fn module_ref(&self, bindings: &BTreeMap<String, String>) -> Result<ModRef, DescriptorError> {
    let module = self.module_name(bindings)?;
    let implements = self
      .implements
      .iter()
      .map(|iface| match &iface.namespace {
        Some(ns) if bindings.contains_key(&*ns.0) => ModuleName::new(
          iface.name.clone(),
          Some(NamespaceName(Text::from(bindings[&*ns.0].as_str()))),
        ),
        _ => iface.clone(),
      })
      .collect();
    Ok(ModRef { module, implements })
  }

  /// A call of the function or defpact `member` (its Pact name) with
  /// `args`: the code `(<module>.<member> (read-msg "a0") ...)` and the
  /// arguments as message data. `at` is the module to call for an
  /// interface's member.
  ///
  /// # Errors
  ///
  /// No such member, the wrong number of arguments, an unbound namespace,
  /// or an interface's member without `at`.
  pub fn call(
    &self,
    member: &str,
    args: &[PactValue],
    bindings: &BTreeMap<String, String>,
    at: Option<&ModuleName>,
  ) -> Result<Call, DescriptorError> {
    let described = self
      .functions
      .get(member)
      .or_else(|| self.pacts.get(member))
      .ok_or_else(|| self.no_member(member))?;
    arity(member, described.params.len(), args.len())?;
    let module = self.target(bindings, at)?;
    let mut code = format!("({module}.{member}");
    let mut data = Vec::with_capacity(args.len());
    for (i, arg) in args.iter().enumerate() {
      let _ = write!(code, " (read-msg \"a{i}\")");
      data.push((Text::from(format!("a{i}")), arg.clone()));
    }
    code.push(')');
    Ok(Call { code, data })
  }

  /// The capability `name` (its Pact name) with `args`, as a signer is
  /// scoped to it.
  ///
  /// # Errors
  ///
  /// As [`Self::call`].
  pub fn capability(
    &self,
    name: &str,
    args: Vec<PactValue>,
    bindings: &BTreeMap<String, String>,
    at: Option<&ModuleName>,
  ) -> Result<SigCapability, DescriptorError> {
    let described = self.capabilities.get(name).ok_or_else(|| self.no_member(name))?;
    arity(name, described.params.len(), args.len())?;
    Ok(SigCapability {
      name: QualifiedName {
        name: Text::from(name),
        module: self.target(bindings, at)?,
      },
      args,
    })
  }

  /// The Pact name of the member generated code calls `js` in `members`
  /// (`functions`, `pacts` or `capabilities`).
  #[must_use]
  pub fn pact_name<'a>(members: &'a BTreeMap<Text, Described>, js: &str) -> Option<&'a Text> {
    members.iter().find(|(_, d)| *d.js == *js).map(|(name, _)| name)
  }

  fn target(
    &self,
    bindings: &BTreeMap<String, String>,
    at: Option<&ModuleName>,
  ) -> Result<ModuleName, DescriptorError> {
    match (self.interface, at) {
      (true, Some(m)) => Ok(m.clone()),
      (true, None) => Err(DescriptorError::NoImplementation(self.name.to_string())),
      (false, _) => self.module_name(bindings),
    }
  }

  fn no_member(&self, member: &str) -> DescriptorError {
    DescriptorError::NoMember {
      module: self.name.to_string(),
      member: member.to_owned(),
    }
  }

  /// The descriptor as compact JSON text, members in name order.
  #[must_use]
  pub fn to_text(&self) -> String {
    let namespace = match &self.namespace {
      DescribedNamespace::Root => Json::Null,
      DescribedNamespace::Fixed(ns) => Json::String(ns.to_string()),
      DescribedNamespace::Bound(home) => Json::object([("bound", Json::String(home.to_string()))]),
    };
    let members =
      |m: &BTreeMap<Text, Described>| Json::object(m.iter().map(|(name, d)| (name.to_string(), described_json(d))));
    let mut fields = vec![
      ("name", Json::String(self.name.to_string())),
      ("namespace", namespace),
      ("functions", members(&self.functions)),
      ("pacts", members(&self.pacts)),
      ("capabilities", members(&self.capabilities)),
    ];
    if self.interface {
      fields.push(("interface", Json::Bool(true)));
    }
    if !self.implements.is_empty() {
      fields.push((
        "implements",
        Json::Array(self.implements.iter().map(|i| Json::String(i.to_string())).collect()),
      ));
    }
    let mut text = Json::object(fields).encode();
    if !self.constants.is_empty() {
      // Values in Pact's stable encoding, which `Json` cannot hold without
      // reading the numbers it writes.
      text.pop();
      text.push_str(",\"constants\":{");
      for (i, (name, value)) in self.constants.iter().enumerate() {
        if i > 0 {
          text.push(',');
        }
        string(&mut text, name);
        text.push(':');
        text.push_str(&value.to_stable_json());
      }
      text.push_str("}}");
    }
    text
  }

  /// Reads a descriptor [`Self::to_text`] wrote.
  ///
  /// # Errors
  ///
  /// Text that is not a descriptor.
  pub fn parse(text: &str) -> Result<Self, DescriptorError> {
    let json = Json::parse(text).ok_or_else(|| bad("not JSON"))?;
    let name = json.get("name").and_then(Json::as_str).ok_or_else(|| bad("no name"))?;
    let namespace = match json.get("namespace") {
      None | Some(Json::Null) => DescribedNamespace::Root,
      Some(Json::String(ns)) => DescribedNamespace::Fixed(Text::from(ns.as_str())),
      Some(j) => DescribedNamespace::Bound(Text::from(
        j.get("bound").and_then(Json::as_str).ok_or_else(|| bad("namespace"))?,
      )),
    };
    let members = |key: &str| -> Result<BTreeMap<Text, Described>, DescriptorError> {
      let Some(Json::Object(m)) = json.get(key) else {
        return Err(bad(key));
      };
      m.iter()
        .map(|(name, d)| Ok((Text::from(name.as_str()), parse_described(d).ok_or_else(|| bad(name))?)))
        .collect()
    };
    let implements = match json.get("implements") {
      None => Vec::new(),
      Some(j) => j
        .as_array()
        .ok_or_else(|| bad("implements"))?
        .iter()
        .map(|i| i.as_str().map(module_name).ok_or_else(|| bad("implements")))
        .collect::<Result<_, _>>()?,
    };
    let constants = match json.get("constants") {
      None => BTreeMap::new(),
      Some(Json::Object(m)) => m
        .iter()
        .map(|(name, v)| {
          let value = PactValue::from_json(v).ok_or_else(|| bad(name))?;
          Ok((Text::from(name.as_str()), value))
        })
        .collect::<Result<_, DescriptorError>>()?,
      Some(_) => return Err(bad("constants")),
    };
    Ok(Self {
      name: Text::from(name),
      namespace,
      interface: matches!(json.get("interface"), Some(Json::Bool(true))),
      implements,
      functions: members("functions")?,
      pacts: members("pacts")?,
      capabilities: members("capabilities")?,
      constants,
    })
  }
}

fn bad(why: &str) -> DescriptorError {
  DescriptorError::Malformed(why.to_owned())
}

fn arity(member: &str, expected: usize, given: usize) -> Result<(), DescriptorError> {
  if expected == given {
    Ok(())
  } else {
    Err(DescriptorError::Arity {
      member: member.to_owned(),
      expected,
      given,
    })
  }
}

fn module_name(name: &str) -> ModuleName {
  match name.rsplit_once('.') {
    Some((ns, n)) => ModuleName::new(n, Some(NamespaceName(Text::from(ns)))),
    None => ModuleName::new(name, None),
  }
}

fn described_json(d: &Described) -> Json {
  let optional = |t: &Option<Type>| t.as_ref().map_or(Json::Null, type_json);
  let mut fields = vec![
    ("js", Json::String(d.js.to_string())),
    ("params", Json::Array(d.params.iter().map(optional).collect())),
  ];
  if d.result.is_some() {
    fields.push(("result", optional(&d.result)));
  }
  if d.event {
    fields.push(("event", Json::Bool(true)));
  }
  if let Some(i) = d.managed {
    fields.push(("managed", Json::Number(i.to_string())));
  }
  if !d.steps.is_empty() {
    fields.push(("steps", Json::Array(d.steps.iter().map(|r| Json::Bool(*r)).collect())));
  }
  Json::object(fields)
}

fn parse_described(j: &Json) -> Option<Described> {
  let optional = |t: &Json| match t {
    Json::Null => Some(None),
    t => parse_type(t).map(Some),
  };
  Some(Described {
    js: Text::from(j.get("js")?.as_str()?),
    params: j
      .get("params")?
      .as_array()?
      .iter()
      .map(optional)
      .collect::<Option<_>>()?,
    result: j.get("result").map_or(Some(None), optional)?,
    event: matches!(j.get("event"), Some(Json::Bool(true))),
    managed: match j.get("managed") {
      None => None,
      Some(Json::Number(n)) => Some(n.parse().ok()?),
      Some(_) => return None,
    },
    steps: match j.get("steps") {
      None => Vec::new(),
      Some(s) => s
        .as_array()?
        .iter()
        .map(|r| match r {
          Json::Bool(b) => Some(*b),
          _ => None,
        })
        .collect::<Option<_>>()?,
    },
  })
}

/// A type as the descriptor writes it: a primitive's name, `"*"`,
/// `"list"`, `"object"`, `{"list": T}`, `{"object": {field: T}}` or
/// `{"module": [interface]}`. A schema keeps its fields, not its name.
fn type_json(t: &Type) -> Json {
  match t {
    Type::Prim(p) => Json::String(prim(*p).to_owned()),
    Type::List(t) => Json::object([("list", type_json(t))]),
    Type::AnyList => Json::String("list".to_owned()),
    Type::Object(s) | Type::Table(s) => Json::object([(
      "object",
      Json::object(s.fields.iter().map(|(f, t)| (f.0.to_string(), type_json(t)))),
    )]),
    Type::AnyObject => Json::String("object".to_owned()),
    Type::ModRef(is) => Json::object([(
      "module",
      Json::Array(is.iter().map(|i| Json::String(i.to_string())).collect()),
    )]),
    Type::CapToken | Type::Any => Json::String("*".to_owned()),
  }
}

fn parse_type(j: &Json) -> Option<Type> {
  if let Some(name) = j.as_str() {
    return Some(match name {
      "*" => Type::Any,
      "list" => Type::AnyList,
      "object" => Type::AnyObject,
      other => Type::Prim(PRIMS.iter().find(|p| prim(**p) == other).copied()?),
    });
  }
  if let Some(t) = j.get("list") {
    return Some(Type::List(Box::new(parse_type(t)?)));
  }
  if let Some(Json::Object(fields)) = j.get("object") {
    let fields = fields
      .iter()
      .map(|(f, t)| Some((Field(Text::from(f.as_str())), parse_type(t)?)))
      .collect::<Option<_>>()?;
    return Some(Type::Object(Schema {
      name: QualifiedName {
        name: Text::default(),
        module: ModuleName::new("", None),
      },
      fields,
    }));
  }
  let interfaces = j.get("module")?.as_array()?;
  let names: Option<BTreeSet<ModuleName>> = interfaces.iter().map(|i| i.as_str().map(module_name)).collect();
  Some(Type::ModRef(names?))
}

const PRIMS: [PrimType; 7] = [
  PrimType::Integer,
  PrimType::Decimal,
  PrimType::Bool,
  PrimType::String,
  PrimType::Guard,
  PrimType::Time,
  PrimType::Unit,
];

fn prim(p: PrimType) -> &'static str {
  match p {
    PrimType::Integer => "integer",
    PrimType::Decimal => "decimal",
    PrimType::Bool => "bool",
    PrimType::String => "string",
    PrimType::Guard => "guard",
    PrimType::Time => "time",
    PrimType::Unit => "unit",
  }
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use kda_pact_value::{ModuleName, NamespaceName, PactValue, PrimType, Type};

  use super::{Described, DescribedNamespace, DescriptorError, ModuleDescriptor};

  fn todos() -> ModuleDescriptor {
    let string = Some(Type::Prim(PrimType::String));
    ModuleDescriptor {
      name: "todos".into(),
      namespace: DescribedNamespace::Bound("app".into()),
      interface: false,
      implements: Vec::new(),
      functions: BTreeMap::from([(
        "create-todo".into(),
        Described {
          js: "createTodo".into(),
          params: vec![string.clone(), None],
          result: string.clone(),
          ..Described::default()
        },
      )]),
      pacts: BTreeMap::from([(
        "archive".into(),
        Described {
          js: "archive".into(),
          steps: vec![true, false],
          ..Described::default()
        },
      )]),
      capabilities: BTreeMap::from([(
        "CREATED".into(),
        Described {
          js: "CREATED".into(),
          params: vec![string],
          event: true,
          managed: Some(0),
          ..Described::default()
        },
      )]),
      constants: BTreeMap::from([("LIMIT".into(), PactValue::Integer(10.into()))]),
    }
  }

  #[test]
  fn round_trips_through_text() {
    let d = todos();
    let text = d.to_text();
    assert_eq!(
      text,
      r#"{"capabilities":{"CREATED":{"event":true,"js":"CREATED","managed":0,"params":["string"]}},"functions":{"create-todo":{"js":"createTodo","params":["string",null],"result":"string"}},"name":"todos","namespace":{"bound":"app"},"pacts":{"archive":{"js":"archive","params":[],"steps":[true,false]}},"constants":{"LIMIT":{"int":10}}}"#
    );
    let read = ModuleDescriptor::parse(&text).unwrap();
    assert_eq!(read.to_text(), text);
    assert_eq!(read.functions, d.functions);
    assert_eq!(
      ModuleDescriptor::pact_name(&read.functions, "createTodo").map(|n| &**n),
      Some("create-todo")
    );
  }

  #[test]
  fn calls_read_their_arguments_from_message_data() {
    let bindings = BTreeMap::from([("app".to_owned(), "n_abc".to_owned())]);
    let evil = PactValue::String("\") (coin.transfer \"x".into());
    let call = todos()
      .call("create-todo", &[evil, PactValue::Bool(true)], &bindings, None)
      .unwrap();
    assert_eq!(
      call.code,
      r#"(n_abc.todos.create-todo (read-msg "a0") (read-msg "a1"))"#
    );
    let data: Vec<(String, String)> = call
      .data
      .iter()
      .map(|(k, v)| (k.to_string(), v.to_stable_json()))
      .collect();
    assert_eq!(
      data,
      [
        ("a0".to_owned(), r#""\") (coin.transfer \"x""#.to_owned()),
        ("a1".to_owned(), "true".to_owned())
      ]
    );
    assert_eq!(
      todos().call("create-todo", &[], &bindings, None).err(),
      Some(DescriptorError::Arity {
        member: "create-todo".to_owned(),
        expected: 2,
        given: 0
      })
    );
    assert_eq!(
      todos()
        .call(
          "create-todo",
          &[PactValue::Unit, PactValue::Unit],
          &BTreeMap::new(),
          None
        )
        .err(),
      Some(DescriptorError::Unbound("app".to_owned()))
    );
  }

  #[test]
  fn interfaces_call_the_module_given() {
    let mut d = todos();
    d.interface = true;
    let coin = ModuleName::new("coin", None::<NamespaceName>);
    let cap = d
      .capability(
        "CREATED",
        vec![PactValue::String("a".into())],
        &BTreeMap::new(),
        Some(&coin),
      )
      .unwrap();
    assert_eq!(cap.name.to_string(), "coin.CREATED");
    assert!(matches!(
      d.capability("CREATED", vec![PactValue::Unit], &BTreeMap::new(), None),
      Err(DescriptorError::NoImplementation(_))
    ));
  }

  #[test]
  fn module_ref_resolves_bound_module_and_interfaces() {
    let mut d = todos();
    d.implements = vec![
      ModuleName::new("fungible-v2", None::<NamespaceName>),
      ModuleName::new("extra", Some(NamespaceName("app".into()))),
    ];
    assert_eq!(
      d.module_ref(&BTreeMap::new()).err(),
      Some(DescriptorError::Unbound("app".to_owned()))
    );
    let bindings = BTreeMap::from([("app".to_owned(), "n_abc".to_owned())]);
    let r = d.module_ref(&bindings).unwrap();
    assert_eq!(r.module.to_string(), "n_abc.todos");
    let specs: Vec<String> = r.implements.iter().map(ToString::to_string).collect();
    assert_eq!(specs, ["n_abc.extra", "fungible-v2"]);
  }
}
