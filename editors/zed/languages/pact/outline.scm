(module
  "module" @context
  name: (identifier) @name
  .
  [
    (identifier)
    (string)
  ]? @context) @item

(interface
  "interface" @context
  name: (identifier) @name) @item

(defun
  "defun" @context
  name: (identifier) @name) @item

(defcap
  "defcap" @context
  name: (identifier) @name) @item

(defpact
  "defpact" @context
  name: (identifier) @name) @item

(step
  [
    "step"
    "step-with-rollback"
  ] @name) @item

(defconst
  "defconst" @context
  name: (identifier) @name) @item

(defschema
  "defschema" @context
  name: (identifier) @name) @item

(deftable
  "deftable" @context
  name: (identifier) @name
  .
  (type_annotation)? @context) @item

(defproperty
  "defproperty" @context
  name: (identifier) @name) @item

; A REPL script's transactions and expectations, by their labels.
(source_file
  (list
    .
    (identifier) @context
    .
    (string) @name
    (#any-of? @context
      "begin-tx" "begin-named-tx" "expect" "expect-failure" "expect-that" "typecheck" "verify")) @item)

(source_file
  (list
    .
    (identifier) @name
    .
    (#eq? @name "begin-tx")) @item)
