; The transactions and expectations of a REPL script, which `pact test FILE:LINE`
; runs one at a time. `@run` places the run button; `@name` names the task.

(source_file
  (list
    .
    (identifier) @_head @run
    .
    (string) @name
    (#any-of? @_head "begin-tx" "begin-named-tx")
    (#set! tag pact-transaction)))

(source_file
  (list
    .
    (identifier) @_head @run @name
    .
    (#eq? @_head "begin-tx")
    (#set! tag pact-transaction)))

(source_file
  (list
    .
    (identifier) @_head @run
    .
    (string) @name
    (#any-of? @_head "expect" "expect-failure" "expect-that" "typecheck" "verify")
    (#set! tag pact-test)))

; A module with `@model` properties or invariants, which `pact verify
; FILE --module NAME` proves.
(module
  name: (identifier) @run @name
  [
    (model_annotation)
    (defun
      (model_annotation))
    (defcap
      (model_annotation))
    (defpact
      (model_annotation))
    (defschema
      (model_annotation))
  ]
  (#set! tag pact-verify))
