//! The verify driver: reads a module's models, evaluates each function
//! with checks symbolically, asks the solver about each check, and replays
//! counterexamples in the VM.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use kda_pact_db::StoredModule;
use kda_pact_ir::{Def, Governance, Interface, Module, ModuleData, Span, Step};
use kda_pact_value::{ModuleName, PactValue, Text};

use crate::encode::{self, Facts};
use crate::model::{Model, event_terms, val_terms};
use crate::prop::elab::{self, Env, TableColumns, ty_of};
use crate::prop::parse::{self, Decl, ParseError};
use crate::prop::{CheckKind as PropKind, DefProperty, ModuleCheck, Pre, PreKind, Prop, Ty};
use crate::replay;
use crate::report::{CheckKind, CheckOutcome, Line, LineKind, Replay, VACUOUS, Verdict, VerifyReport};
use crate::smt::{Answer, Session, SolverConfig, TermId};
use crate::sym::value::{Code, Locals, Part, Val};
use crate::sym::{EventKind, PactCtx, Stop, Sym, World, function_body};

/// Where verification finds the module and everything it uses.
pub trait ModuleSource {
  /// A loaded module or interface, with the definitions it uses from
  /// others, as stored.
  fn stored(&self, name: &ModuleName) -> Option<Arc<StoredModule>>;
  /// Every loaded module and interface.
  fn names(&self) -> Vec<ModuleName>;
}

#[derive(Clone, Debug)]
pub struct VerifyOptions {
  pub solver: SolverConfig,
  /// Writes one replayable SMT-LIB2 script per solver query here.
  pub smt_dir: Option<PathBuf>,
  /// Runs every counterexample in the VM.
  pub replay: bool,
}

impl Default for VerifyOptions {
  fn default() -> Self {
    Self {
      solver: SolverConfig::z3(),
      smt_dir: None,
      replay: true,
    }
  }
}

/// Verifies the properties and invariants of a loaded module.
#[must_use]
pub fn verify_module(name: &ModuleName, source: &dyn ModuleSource, options: &VerifyOptions) -> VerifyReport {
  let stored: BTreeMap<ModuleName, Arc<StoredModule>> = source
    .names()
    .into_iter()
    .filter_map(|n| source.stored(&n).map(|s| (n, s)))
    .collect();
  let world = World {
    modules: stored.iter().map(|(n, s)| (n.clone(), s.module.clone())).collect(),
  };
  let mut v = Verifier {
    world: &world,
    stored: &stored,
    options,
    lines: Vec::new(),
    checks: Vec::new(),
  };
  match world.modules.get(name) {
    Some(ModuleData::Module(m)) => v.module(m),
    Some(ModuleData::Interface(i)) => v.interface(i),
    None => v.lines.push(Line {
      kind: LineKind::Failure,
      span: None,
      text: format!("No module named {name}"),
    }),
  }
  let mut lines = v.lines;
  lines.sort_by(|a, b| {
    let key = |l: &Line| {
      l.span
        .as_ref()
        .map(|s| (s.source.as_str().to_owned(), s.start.line, s.start.col))
    };
    key(a).cmp(&key(b))
  });
  VerifyReport {
    module: name.clone(),
    lines,
    checks: v.checks,
  }
}

fn location(span: &Span) -> String {
  format!("{}:{}:{}", span.source, span.start.line + 1, span.start.col)
}

struct Verifier<'a> {
  world: &'a World,
  stored: &'a BTreeMap<ModuleName, Arc<StoredModule>>,
  options: &'a VerifyOptions,
  lines: Vec<Line>,
  checks: Vec<CheckOutcome>,
}

/// A check about to be run.
struct Pending {
  kind: CheckKind,
  /// The property, or why it is unsupported.
  prop: Result<Prop, String>,
  /// For an invariant: its table and position among the table's.
  invariant: Option<(Text, usize)>,
  span: Span,
}

/// The lines and verdicts of one job.
type JobResult = (Vec<Line>, Vec<CheckOutcome>);

/// What a module's checks share.
struct ModuleCtx {
  props: BTreeMap<Text, DefProperty>,
  module_checks: Vec<ModuleCheck>,
  consts: BTreeMap<Text, PactValue>,
  tables: BTreeMap<Text, TableColumns>,
  /// By table key (`module.table`), with each invariant's span.
  invariants: BTreeMap<Text, Vec<(Prop, Span)>>,
  signatures: BTreeMap<Text, kda_pact_typecheck::Signature>,
}

/// A function or defpact with checks.
struct Job<'m> {
  m: &'m Arc<Module>,
  def: usize,
  name: Text,
  args: Vec<(Text, Option<Ty>)>,
  pending: Vec<Pending>,
}

/// A function evaluated, with its solver session.
struct Analysis<'w> {
  sym: Sym<'w>,
  facts: Facts,
  fqn: String,
  session: Session,
}

/// What evaluating a function produced.
struct Run<'w> {
  sym: Sym<'w>,
  result: Option<Val>,
}

impl Verifier<'_> {
  fn parse_failure(&mut self, e: &ParseError) {
    self.lines.push(Line {
      kind: LineKind::Failure,
      span: None,
      text: format!("{}: could not parse {}: {}", location(&e.span), e.expr, e.message),
    });
  }

  fn interface(&mut self, i: &Interface) {
    let mut props = BTreeMap::new();
    if let Some(model) = &i.models.module {
      match parse::module_decls(model) {
        Ok(decls) => {
          for d in decls {
            if let Decl::DefProperty(n, p) = d {
              props.insert(n, p);
            }
          }
        },
        Err(e) => return self.parse_failure(&e),
      }
    }
    let mut errors = Vec::new();
    for def in &i.defs {
      let (name, args) = match def {
        kda_pact_ir::IfDef::Defun(f) => (&f.spec.name, &f.args),
        kda_pact_ir::IfDef::Pact(p) => (&p.spec.name, &p.args),
        kda_pact_ir::IfDef::Cap(c) => (&c.spec.name, &c.args),
        _ => continue,
      };
      let Some(model) = i.models.defs.get(name) else { continue };
      let checks = match parse::function_checks(model) {
        Ok(c) => c,
        Err(e) => return self.parse_failure(&e),
      };
      let mut known: BTreeSet<Text> = args.iter().map(|a| a.name.clone()).collect();
      known.extend(props.keys().cloned());
      known.extend(i.defs.iter().map(|d| Text::from(d.name())));
      for (_, body) in checks {
        free_names(&body, &mut Vec::new(), &known, &mut errors);
      }
    }
    if !errors.is_empty() {
      let mut text = String::from("Scope checking errors");
      for (span, n) in errors {
        let _ = write!(text, "\n{}: Variable not in scope: {n}", location(&span));
      }
      self.lines.push(Line {
        kind: LineKind::Failure,
        span: None,
        text,
      });
    }
  }

  /// Everything about the module the checks of its functions share; `None`
  /// once a parse failure has been reported.
  fn context(&mut self, m: &Arc<Module>) -> Option<ModuleCtx> {
    let mut props: BTreeMap<Text, DefProperty> = BTreeMap::new();
    let mut module_checks = Vec::new();
    if let Some(model) = &m.models.module {
      match parse::module_decls(model) {
        Ok(decls) => {
          for d in decls {
            match d {
              Decl::DefProperty(n, p) => {
                props.insert(n, p);
              },
              Decl::Check(c) => module_checks.push(c),
            }
          }
        },
        Err(e) => {
          self.parse_failure(&e);
          return None;
        },
      }
    }
    for (other, data) in &self.world.modules {
      if other == &m.name {
        continue;
      }
      let models = match data {
        ModuleData::Module(o) => &o.models,
        ModuleData::Interface(i) => &i.models,
      };
      if let Some(Ok(decls)) = models.module.as_ref().map(parse::module_decls) {
        for d in decls {
          if let Decl::DefProperty(n, p) = d {
            props.entry(n).or_insert(p);
          }
        }
      }
    }
    let consts = m
      .defs
      .iter()
      .filter_map(|d| match d {
        Def::Const(c) => match &c.value {
          kda_pact_ir::ConstValue::Value(v) => Some((c.spec.name.clone(), v.clone())),
          kda_pact_ir::ConstValue::Term(_) => None,
        },
        _ => None,
      })
      .collect();
    let mut tables = BTreeMap::new();
    for d in &m.defs {
      if let Def::Table(t) = d {
        let columns = t
          .schema
          .fields
          .iter()
          .filter_map(|(k, ty)| Some((k.0.clone(), ty_of(ty)?)))
          .collect();
        tables.insert(t.name.clone(), TableColumns { columns });
      }
    }
    let signatures = kda_pact_typecheck::check_module(m, &TypeSource(self.world))
      .signatures
      .into_iter()
      .map(|s| (s.name.clone(), s))
      .collect();
    let mut ctx = ModuleCtx {
      props,
      module_checks,
      consts,
      tables,
      invariants: BTreeMap::new(),
      signatures,
    };
    for d in &m.defs {
      let used = |s: &kda_pact_ir::DefSchema| {
        m.defs
          .iter()
          .any(|t| matches!(t, Def::Table(t) if t.schema.name.name == s.name))
      };
      if let Def::Schema(s) = d
        && used(s)
        && let Some(model) = m.models.defs.get(&s.name)
      {
        self.invariants(m, s, model, &mut ctx)?;
      }
    }
    Some(ctx)
  }

  /// A schema's invariants, attached to every table of the schema.
  fn invariants(
    &mut self,
    m: &Arc<Module>,
    s: &kda_pact_ir::DefSchema,
    model: &kda_pact_ir::Model,
    ctx: &mut ModuleCtx,
  ) -> Option<()> {
    let pres = match parse::invariants(model) {
      Ok(p) => p,
      Err(e) => {
        self.parse_failure(&e);
        return None;
      },
    };
    let columns: BTreeMap<Text, Ty> = s
      .schema
      .fields
      .iter()
      .filter_map(|(k, t)| Some((k.0.clone(), ty_of(t)?)))
      .collect();
    let env = Env {
      args: &[],
      result: None,
      consts: &ctx.consts,
      props: &ctx.props,
      tables: &ctx.tables,
      columns: Some(&columns),
    };
    let mut elaborated = Vec::new();
    for pre in &pres {
      let message = match elab::elaborate(&env, pre) {
        Ok(p) if invariant_ok(&p) => {
          elaborated.push((p, pre.span.clone()));
          continue;
        },
        Ok(_) => format!("encountered a term that's only valid in properties, and not invariants: {pre}"),
        Err(e) => e.message,
      };
      self.parse_failure(&ParseError {
        span: pre.span.clone(),
        expr: pre.to_string(),
        message,
      });
      return None;
    }
    for t in &m.defs {
      if let Def::Table(t) = t
        && t.schema.name.name == s.name
      {
        let key = Text::from(format!("{}.{}", m.name, t.name));
        ctx
          .invariants
          .entry(key)
          .or_default()
          .extend(elaborated.iter().cloned());
      }
    }
    Some(())
  }

  fn module(&mut self, m: &Arc<Module>) {
    let Some(ctx) = self.context(m) else { return };
    for d in &m.defs {
      if let Def::Pact(p) = d
        && let Some(model) = m.models.defs.get(&p.spec.name)
        && model.props.iter().any(mentions_result)
      {
        self.lines.push(Line {
          kind: LineKind::Failure,
          span: None,
          text: "Invalid usage of `result` within a defpact model".to_owned(),
        });
        return;
      }
    }
    let mut order: Vec<usize> = (0..m.defs.len()).collect();
    order.sort_by_key(|&i| {
      let s = def_span(&m.defs[i]);
      (s.start.line, s.start.col)
    });
    let mut jobs = Vec::new();
    for def in order {
      match self.job(m, &ctx, def) {
        Ok(Some(job)) => jobs.push(job),
        Ok(None) => {},
        Err(()) => return,
      }
    }
    let invariants: BTreeMap<Text, Vec<Prop>> = ctx
      .invariants
      .iter()
      .map(|(k, v)| (k.clone(), v.iter().map(|(p, _)| p.clone()).collect()))
      .collect();
    for (lines, checks) in self.run_jobs(&jobs, &invariants) {
      for l in lines {
        if !self.lines.iter().any(|x| x.span == l.span && x.text == l.text) {
          self.lines.push(l);
        }
      }
      self.checks.extend(checks);
    }
    for ((pact, _), model) in &m.models.steps {
      let p = Pending {
        kind: CheckKind::Property,
        prop: Err(String::new()),
        invariant: None,
        span: model.span.clone(),
      };
      let why = "the model of a single defpact step is not checked";
      self.record(
        pact,
        &p,
        Verdict::Unsupported(why.to_owned()),
        Some(format!("Unsupported: {why}")),
      );
    }
  }

  /// Verifies each job, several at once (each with its own solver
  /// process); the results come back in the jobs' order.
  fn run_jobs(&self, jobs: &[Job<'_>], invariants: &BTreeMap<Text, Vec<Prop>>) -> Vec<JobResult> {
    let workers = std::thread::available_parallelism()
      .map_or(1, std::num::NonZeroUsize::get)
      .min(jobs.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<JobResult>>> = jobs.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
      for _ in 0..workers {
        scope.spawn(|| {
          loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(job) = jobs.get(i) else { break };
            let mut v = Verifier {
              world: self.world,
              stored: self.stored,
              options: self.options,
              lines: Vec::new(),
              checks: Vec::new(),
            };
            v.function(job, invariants);
            if let Ok(mut slot) = results[i].lock() {
              *slot = Some((v.lines, v.checks));
            }
          }
        });
      }
    });
    results
      .into_iter()
      .filter_map(|r| r.into_inner().ok().flatten())
      .collect()
  }

  /// The checks of a function or defpact; `Err` once a parse failure has
  /// been reported, `None` when it has nothing to check.
  fn job<'m>(&mut self, m: &'m Arc<Module>, ctx: &ModuleCtx, def: usize) -> Result<Option<Job<'m>>, ()> {
    let (name, args, ret, is_pact) = match &m.defs[def] {
      Def::Defun(d) => (&d.spec.name, &d.args, &d.spec.ty, false),
      Def::Pact(p) => (&p.spec.name, &p.args, &p.spec.ty, true),
      _ => return Ok(None),
    };
    let sig = ctx.signatures.get(name);
    let arg_tys: Vec<(Text, Option<Ty>)> = args
      .iter()
      .enumerate()
      .map(|(k, a)| {
        let ty = match &a.ty {
          Some(t) => ty_of(t),
          None => sig
            .and_then(|s| s.params.get(k).cloned().flatten())
            .as_ref()
            .and_then(ty_of),
        };
        (a.name.clone(), ty)
      })
      .collect();
    let result = match (is_pact, ret) {
      (true, _) => None,
      (false, Some(t)) => ty_of(t),
      (false, None) => sig.and_then(|s| s.result.as_ref()).and_then(ty_of),
    };
    let mut pres: Vec<(PropKind, Pre)> = ctx
      .module_checks
      .iter()
      .filter(|c| c.scope.applies(name))
      .map(|c| (c.kind, c.body.clone()))
      .collect();
    let mut models: Vec<&kda_pact_ir::Model> = m.models.defs.get(name).into_iter().collect();
    for iface in &m.implements {
      if let Some(ModuleData::Interface(i)) = self.world.modules.get(iface)
        && let Some(model) = i.models.defs.get(name)
      {
        models.push(model);
      }
    }
    for model in models {
      match parse::function_checks(model) {
        Ok(c) => pres.extend(c),
        Err(e) => {
          self.parse_failure(&e);
          return Err(());
        },
      }
    }
    let env = Env {
      args: &arg_tys,
      result,
      consts: &ctx.consts,
      props: &ctx.props,
      tables: &ctx.tables,
      columns: None,
    };
    let mut pending = Vec::new();
    for (kind, pre) in &pres {
      let prop = match elab::elaborate(&env, pre) {
        Ok(p) => Ok(p),
        Err(e) if e.unsupported => Err(e.message),
        Err(e) => {
          self.parse_failure(&ParseError {
            span: pre.span.clone(),
            expr: pre.to_string(),
            message: e.message,
          });
          return Err(());
        },
      };
      let kind = match kind {
        PropKind::Property => CheckKind::Property,
        PropKind::SucceedsWhen => CheckKind::SucceedsWhen,
        PropKind::FailsWhen => CheckKind::FailsWhen,
      };
      pending.push(Pending {
        kind,
        prop,
        invariant: None,
        span: pre.span.clone(),
      });
    }
    for (key, invs) in &ctx.invariants {
      for (j, (_, span)) in invs.iter().enumerate() {
        pending.push(Pending {
          kind: CheckKind::Invariant,
          prop: Err(String::new()),
          invariant: Some((key.clone(), j)),
          span: span.clone(),
        });
      }
    }
    Ok((!pending.is_empty()).then(|| Job {
      m,
      def,
      name: name.clone(),
      args: arg_tys,
      pending,
    }))
  }

  fn record(&mut self, function: &Text, p: &Pending, verdict: Verdict, text: Option<String>) {
    if let Some(text) = text {
      self.lines.push(Line {
        kind: LineKind::Failure,
        span: Some(p.span.clone()),
        text,
      });
    }
    self.checks.push(CheckOutcome {
      function: function.clone(),
      kind: p.kind,
      span: p.span.clone(),
      verdict,
    });
  }

  /// A function the encoding cannot evaluate: reported once, where the
  /// code is, and every check of it left unconcluded.
  fn unsupported(&mut self, job: &Job<'_>, why: &str, at: Span) {
    self.lines.push(Line {
      kind: LineKind::Failure,
      span: Some(at),
      text: format!(
        "Unsupported in {}.{}: {why} ({} checks not verified)",
        job.m.name,
        job.name,
        job.pending.len()
      ),
    });
    for p in &job.pending {
      self.record(&job.name, p, Verdict::Unsupported(why.to_owned()), None);
    }
  }

  fn function(&mut self, job: &Job<'_>, invariants: &BTreeMap<Text, Vec<Prop>>) {
    if let Some((n, _)) = job.args.iter().find(|(_, t)| t.is_none()) {
      let at = def_span(&job.m.defs[job.def]).clone();
      return self.unsupported(job, &format!("couldn't translate argument type of {n}"), at);
    }
    let arg_tys: Vec<(Text, Ty)> = job
      .args
      .iter()
      .filter_map(|(n, t)| Some((n.clone(), t.clone()?)))
      .collect();
    let world = self.world;
    let Run { mut sym, result } = match evaluate(world, job.m, job.def, &arg_tys, invariants) {
      Ok(r) => r,
      Err(stop) => return self.unsupported(job, &stop.message, stop.span),
    };
    for (span, text) in std::mem::take(&mut sym.warnings) {
      if !self
        .lines
        .iter()
        .any(|l| l.span.as_ref() == Some(&span) && l.text == text)
      {
        self.lines.push(Line {
          kind: LineKind::Warning,
          span: Some(span),
          text,
        });
      }
    }
    let facts = facts(&mut sym, job.m, result);
    let encoded: Vec<Result<encode::Encoded, String>> = job
      .pending
      .iter()
      .map(|p| match (&p.invariant, &p.prop) {
        (Some(key), _) => {
          let goals = sym.inv_goals.get(key).cloned().unwrap_or_default();
          let holds = sym.t.and_all(&goals);
          let undefined = sym.t.fls();
          Ok(encode::Encoded {
            holds,
            undefined,
            keysets: Vec::new(),
          })
        },
        (None, Ok(prop)) => encode::property(&mut sym.t, prop, &facts),
        (None, Err(why)) => Err(why.clone()),
      })
      .collect();
    let mut session = match Session::start(&self.options.solver) {
      Ok(s) => s,
      Err(e) => {
        for p in &job.pending {
          self.record(
            &job.name,
            p,
            Verdict::Unknown(e.clone()),
            Some(format!("SMT solver error: {e}")),
          );
        }
        return;
      },
    };
    for a in sym.assumptions.clone() {
      session.assert(&sym.t, a);
    }
    let mut an = Analysis {
      sym,
      facts,
      fqn: format!("{}.{}", job.m.name, job.name),
      session,
    };
    for (index, (p, e)) in job.pending.iter().zip(encoded).enumerate() {
      match e {
        Ok(e) => self.check(job, &mut an, index, p, &e),
        Err(why) => self.record(
          &job.name,
          p,
          Verdict::Unsupported(why.clone()),
          Some(format!("Unsupported: {why}")),
        ),
      }
    }
  }

  fn check(&mut self, job: &Job<'_>, an: &mut Analysis<'_>, index: usize, p: &Pending, e: &encode::Encoded) {
    let success = an.facts.success;
    let not_holds = an.sym.t.not(e.holds);
    let not_success = an.sym.t.not(success);
    let (main, expect_success) = match p.kind {
      CheckKind::Property => {
        match self.query(an, &[success, e.undefined], &job.name, index, "validation") {
          Answer::Unsat => {},
          Answer::Sat => {
            an.session.pop();
            return self.record(
              &job.name,
              p,
              Verdict::InvalidProperty,
              Some("Invalid model failure: the property is undefined for some values (a division by zero or an index out of range)".to_owned()),
            );
          },
          other => return self.unknown(&job.name, p, &other),
        }
        match self.query(an, &[success], &job.name, index, "satisfaction") {
          Answer::Sat => an.session.pop(),
          Answer::Unsat => return self.record(&job.name, p, Verdict::Vacuous, Some(VACUOUS.to_owned())),
          other => return self.unknown(&job.name, p, &other),
        }
        ([success, not_holds], true)
      },
      CheckKind::Invariant => ([success, not_holds], true),
      CheckKind::SucceedsWhen => ([e.holds, not_success], false),
      CheckKind::FailsWhen => ([e.holds, success], true),
    };
    match self.query(an, &main, &job.name, index, "check") {
      Answer::Unsat => self.record(&job.name, p, Verdict::Verified, None),
      Answer::Sat => {
        let mut found = self.counterexample(job, an, p, e, expect_success);
        // A counterexample the VM cannot build (a guard whose principal or
        // rendering names no key) is replaced by one it can, if any.
        if matches!(found.0, Replay::Diverged(_)) && !an.sym.prefer.is_empty() {
          let mut preferred = main.to_vec();
          preferred.extend(an.sym.prefer.iter().copied());
          if self.query(an, &preferred, &job.name, index, "check-preferred") == Answer::Sat {
            found = self.counterexample(job, an, p, e, expect_success);
          }
        }
        let (replay, text) = found;
        self.record(&job.name, p, Verdict::Falsified { replay }, Some(text));
      },
      other => self.unknown(&job.name, p, &other),
    }
  }

  fn unknown(&mut self, name: &Text, p: &Pending, sat: &Answer) {
    let (reason, text) = match sat {
      Answer::Unknown(r) if r == "timeout" || r == "canceled" => (r.clone(), "SMT solver timeout".to_owned()),
      Answer::Unknown(r) => (r.clone(), format!("The solver returned 'unknown':\n{r}")),
      Answer::Error(r) => (r.clone(), format!("SMT solver error: {r}")),
      Answer::Sat | Answer::Unsat => (String::new(), String::new()),
    };
    self.record(name, p, Verdict::Unknown(reason), Some(text));
  }

  /// Runs one query, leaving it pushed when satisfiable (for the model).
  fn query(&mut self, an: &mut Analysis<'_>, assertions: &[TermId], name: &str, index: usize, what: &str) -> Answer {
    let s = &mut an.session;
    s.push();
    for &a in assertions {
      s.assert(&an.sym.t, a);
    }
    let r = s.check();
    if let Some(dir) = &self.options.smt_dir {
      let file = dir.join(format!(
        "{}-{}-{index}-{what}.smt2",
        crate::smt::term::sanitize(&an.sym.target.to_string()),
        crate::smt::term::sanitize(name)
      ));
      let _ = std::fs::create_dir_all(dir);
      let _ = std::fs::write(file, format!("{}(get-model)\n", s.transcript()));
    }
    if r != Answer::Sat {
      s.pop();
    }
    r
  }

  /// Reads the counterexample of the satisfied query (and pops it), replays
  /// it, and renders it.
  fn counterexample(
    &self,
    job: &Job<'_>,
    an: &mut Analysis<'_>,
    p: &Pending,
    e: &encode::Encoded,
    expect_success: bool,
  ) -> (Replay, String) {
    let sym = &an.sym;
    let mut terms = Vec::new();
    for ev in &sym.events {
      event_terms(ev, &mut terms);
    }
    if let Some(r) = &an.facts.result {
      val_terms(r, &mut terms);
    }
    terms.push(an.facts.success);
    replay::input_terms(sym, &mut terms);
    for (n, g) in &e.keysets {
      terms.push(*n);
      terms.push(*g);
    }
    let model = Model::query(&mut an.session, &sym.t, &terms);
    an.session.pop();
    let mut model = match model {
      Ok(m) => m,
      Err(err) => {
        let text = format!(
          "Invalidating model found in {}\n  (the model could not be read: {err})",
          an.fqn
        );
        return (Replay::Diverged(err), text);
      },
    };
    model.bind_keys(&sym.t, &sym.inputs.guard_texts);
    let aborted = model.bool(&sym.t, an.facts.success) == Some(false);
    let trace = model.trace(&sym.t, &sym.events, aborted);
    let replay = if self.options.replay {
      let case = replay::Case {
        stored: self.stored,
        module: job.m,
        function: &job.name,
        sym,
        facts: &an.facts,
        model: &model,
        kind: p.kind,
        prop: p.prop.as_ref().ok(),
        expect_success,
        solver: &self.options.solver,
      };
      match replay::replay(&case) {
        Ok(()) => Replay::Confirmed,
        Err(why) => Replay::Diverged(why),
      }
    } else {
      Replay::Skipped
    };
    let mut text = format!("Invalidating model found in {}\n{trace}", an.fqn);
    if let Replay::Diverged(why) = &replay {
      let _ = writeln!(text, "  (this counterexample did not replay in the VM: {why})");
    }
    (replay, text.trim_end().to_owned())
  }
}

/// A function or defpact evaluated symbolically, with the capabilities it
/// requires without acquiring assumed granted by its caller.
fn evaluate<'w>(
  world: &'w World,
  m: &Arc<Module>,
  def: usize,
  args: &[(Text, Ty)],
  invariants: &'w BTreeMap<Text, Vec<Prop>>,
) -> Result<Run<'w>, Stop> {
  let mut assumed = BTreeSet::new();
  for _ in 0..4 {
    let run = evaluate_once(world, m, def, args, invariants, assumed.clone())?;
    if run.sym.unenclosed.is_subset(&assumed) {
      return Ok(run);
    }
    assumed.extend(run.sym.unenclosed.iter().cloned());
  }
  evaluate_once(world, m, def, args, invariants, assumed)
}

fn module_tables(sym: &mut Sym<'_>, m: &Arc<Module>) -> Result<(), Stop> {
  for d in &m.defs {
    if let Def::Table(t) = d {
      let v = sym.top_level(&t.span, &m.name, &t.name)?;
      if let Val::Table(r) = v {
        // A table the encoding cannot store is only a problem for code
        // that uses it.
        let _ = sym.table_state(&t.span, &r);
      }
    }
  }
  Ok(())
}

fn evaluate_once<'w>(
  world: &'w World,
  m: &Arc<Module>,
  def: usize,
  args: &[(Text, Ty)],
  invariants: &'w BTreeMap<Text, Vec<Prop>>,
  assumed: BTreeSet<(ModuleName, Text)>,
) -> Result<Run<'w>, Stop> {
  let mut sym = Sym::new(world, m.name.clone(), invariants, assumed);
  let span = def_span(&m.defs[def]).clone();
  let mut vals = Vec::new();
  for (n, t) in args {
    let Some(v) = Val::fresh(&mut sym.t, n, t) else {
      return Err(Stop {
        span,
        message: format!("couldn't translate argument type of {n}"),
      });
    };
    vals.push(v.clone());
    sym.inputs.args.push((n.clone(), v));
  }
  module_tables(&mut sym, m)?;
  let locals = Locals::default().extend(vals.iter().cloned());
  match &m.defs[def] {
    Def::Defun(d) => {
      sym.event(EventKind::Enter {
        what: "function",
        name: format!("{}.{}", m.name, d.spec.name),
        args: sym.inputs.args.clone(),
      });
      let code = Code {
        module: m.clone(),
        def,
        part: Part::Main,
      };
      sym.st.depth = 1;
      let r = sym.eval(&code, function_body(&d.body), &locals)?;
      let r = sym.returned(&span, r, d.spec.ty.as_ref())?;
      sym.st.depth = 0;
      sym.event(EventKind::Return(r.clone()));
      Ok(Run { sym, result: Some(r) })
    },
    Def::Pact(p) => {
      evaluate_pact(&mut sym, m, def, p, &locals, span)?;
      Ok(Run { sym, result: None })
    },
    _ => Err(Stop {
      span,
      message: "not a function".to_owned(),
    }),
  }
}

/// A defpact's steps in order, each later one a new transaction that the
/// model may cancel (running the previous step's rollback) or never run.
fn evaluate_pact(
  sym: &mut Sym<'_>,
  m: &Arc<Module>,
  def: usize,
  p: &kda_pact_ir::DefPact,
  locals: &Locals,
  span: Span,
) -> Result<(), Stop> {
  sym.event(EventKind::Enter {
    what: "pact",
    name: format!("{}.{}", m.name, p.spec.name),
    args: sym.inputs.args.clone(),
  });
  let id = sym.t.fresh("pact_id", crate::smt::Sort::Str);
  sym.inputs.pact_id = Some(id);
  sym.st.depth = 1;
  let root_path = sym.st.path;
  let mut path = root_path;
  for (i, step) in p.steps.iter().enumerate() {
    if matches!(step, Step::LegacyEntity { .. } | Step::LegacyEntityWithRollback { .. }) {
      return Err(Stop {
        span,
        message: "a defpact step with an entity".to_owned(),
      });
    }
    let resumable = sym.st.pact.as_ref().and_then(|c| c.yielded.clone());
    if i > 0 {
      let cancel = sym.t.fresh(&format!("cancel_{i}"), crate::smt::Sort::Bool);
      sym.inputs.cancels.push((i, cancel));
      new_transaction(sym, m, i)?;
      if let Step::WithRollback(..) = &p.steps[i - 1] {
        sym.st.path = sym.t.and(path, cancel);
        sym.event(EventKind::Rollback(i - 1));
        sym.st.pact = Some(PactCtx {
          id,
          yielded: None,
          resumable: None,
          has_rollback: true,
        });
        let code = Code {
          module: m.clone(),
          def,
          part: Part::Rollback(i - 1),
        };
        let body = code.body().root();
        sym.eval(&code, body, locals)?;
      }
      let nc = sym.t.not(cancel);
      path = sym.t.and(path, nc);
      sym.st.path = path;
      sym.event(EventKind::StepBoundary(i));
    }
    sym.st.pact = Some(PactCtx {
      id,
      yielded: None,
      resumable,
      has_rollback: matches!(step, Step::WithRollback(..)),
    });
    let code = Code {
      module: m.clone(),
      def,
      part: Part::Step(i),
    };
    let body = code.body().root();
    sym.st.path = path;
    sym.eval(&code, body, locals)?;
  }
  sym.st.path = root_path;
  sym.st.depth = 0;
  Ok(())
}

/// A defpact's next step: a new transaction, after which anything in the
/// database may have changed.
fn new_transaction(sym: &mut Sym<'_>, m: &Arc<Module>, step: usize) -> Result<(), Stop> {
  sym.prev_exists = sym.st.db.iter().map(|(k, s)| (k.clone(), s.exists)).collect();
  sym.st.db.clear();
  sym.st.grants.clear();
  sym.st.managed.clear();
  sym.tx = step;
  sym.tx_suffix = format!("__s{step}");
  module_tables(sym, m)
}

fn facts(sym: &mut Sym<'_>, m: &Arc<Module>, result: Option<Val>) -> Facts {
  let governance = match &m.governance {
    Governance::KeySet(k) => {
      let name = sym.t.str(&k.to_string());
      let f = sym
        .t
        .declare("keyset", vec![crate::smt::Sort::Str], crate::smt::Sort::Guard);
      let g = sym.t.app(f, vec![name]);
      let pf = sym
        .t
        .declare("passes", vec![crate::smt::Sort::Guard], crate::smt::Sort::Bool);
      sym.t.app(pf, vec![g])
    },
    Governance::Capability(_) => sym.t.fresh("governance_passes", crate::smt::Sort::Bool),
  };
  let mut table_types = BTreeMap::new();
  for d in &m.defs {
    if let Def::Table(t) = d {
      let cols: Option<BTreeMap<Text, Ty>> = t
        .schema
        .fields
        .iter()
        .map(|(k, ty)| Some((k.0.clone(), ty_of(ty)?)))
        .collect();
      if let Some(cols) = cols {
        table_types.insert(Text::from(format!("{}.{}", m.name, t.name)), cols);
      }
    }
  }
  Facts {
    module_prefix: format!("{}.", m.name),
    args: sym.inputs.args.iter().map(|(_, v)| v.clone()).collect(),
    result,
    success: sym.st.ok,
    governance,
    reads: sym.reads.clone(),
    writes: sym.writes.clone(),
    enforced: sym.enforced.clone(),
    initial: sym
      .inputs
      .tables
      .first()
      .map(|t| t.iter().map(|(k, (s, _))| (k.clone(), s.clone())).collect())
      .unwrap_or_default(),
    last: sym.st.db.clone(),
    table_types,
  }
}

fn def_span(d: &Def) -> &Span {
  match d {
    Def::Defun(d) => &d.span,
    Def::Const(d) => &d.span,
    Def::Cap(d) => &d.span,
    Def::Schema(d) => &d.span,
    Def::Table(d) => &d.span,
    Def::Pact(d) => &d.span,
  }
}

fn invariant_ok(p: &Prop) -> bool {
  let mut ok = true;
  p.visit(&mut |n| ok &= n.op.in_invariants());
  ok
}

fn mentions_result(p: &kda_pact_ir::Prop) -> bool {
  match &p.kind {
    kda_pact_ir::PropKind::Atom(kda_pact_ir::PropAtom::Name(n)) => &**n == "result",
    kda_pact_ir::PropKind::Seq(items) | kda_pact_ir::PropKind::List(items) => items.iter().any(mentions_result),
    kda_pact_ir::PropKind::Atom(_) => false,
  }
}

const BUILTIN_PROP_NAMES: &[&str] = &["result", "abort", "success", "governance-passes", "true", "false"];

/// Names in a property that nothing binds, for interfaces.
fn free_names(p: &Pre, bound: &mut Vec<Text>, known: &BTreeSet<Text>, out: &mut Vec<(Span, Text)>) {
  match &p.kind {
    PreKind::Name(n) => {
      if !bound.contains(n) && !known.contains(n) && !BUILTIN_PROP_NAMES.contains(&&**n) {
        out.push((p.span.clone(), n.clone()));
      }
    },
    PreKind::App(_, args) | PreKind::List(args) => args.iter().for_each(|a| free_names(a, bound, known, out)),
    PreKind::Object(fields) => fields.iter().for_each(|(_, v)| free_names(v, bound, known, out)),
    PreKind::Quant { binders, body, .. } => {
      let n = bound.len();
      bound.extend(binders.iter().map(|b| b.name.clone()));
      free_names(body, bound, known, out);
      bound.truncate(n);
    },
    PreKind::Int(_) | PreKind::Dec(_) | PreKind::Str(_) | PreKind::Bool(_) => {},
  }
}

struct TypeSource<'a>(&'a World);

impl kda_pact_typecheck::ModuleSource for TypeSource<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.0.modules.get(name).cloned()
  }
}
