; Overlapping patterns are kept disjoint with predicates: editors disagree on
; whether the first or the last matching pattern wins.

(comment) @comment

(string) @string

(symbol) @string.special.symbol

(number) @number

(boolean) @boolean

[
  "module"
  "interface"
  "defun"
  "defcap"
  "defpact"
  "defconst"
  "defschema"
  "deftable"
  "defproperty"
  "use"
  "implements"
  "bless"
  "let"
  "let*"
  "lambda"
  "step"
  "step-with-rollback"
] @keyword

(keyword) @keyword

(doc_annotation
  "@doc" @attribute
  (string) @string.documentation)

(model_annotation
  "@model" @attribute)

(annotation) @attribute

(module
  name: (identifier) @type)

(module
  name: (identifier)
  .
  (identifier) @function)

(interface
  name: (identifier) @type)

(use
  module: (identifier) @type)

(use
  module: (qualified_identifier
    (identifier) @type .))

(implements
  interface: (identifier) @type)

(implements
  interface: (qualified_identifier
    (identifier) @type .))

(qualified_identifier
  (identifier) @type
  .
  (identifier))

(defun
  name: (identifier) @function)

(defcap
  name: (identifier) @function)

(defpact
  name: (identifier) @function)

(defproperty
  name: (identifier) @function)

(defconst
  name: (identifier) @constant)

(defschema
  name: (identifier) @type)

(defschema
  (identifier) @property
  .
  (type_annotation))

(deftable
  name: (identifier) @constant)

(defun
  parameters: (parameter_list)
  .
  (string) @string.documentation)

(defcap
  parameters: (parameter_list)
  .
  (string) @string.documentation)

(defpact
  parameters: (parameter_list)
  .
  (string) @string.documentation)

(parameter
  name: (identifier) @variable.parameter)

(binding
  name: (identifier) @variable)

(pair
  key: [
    (string)
    (symbol)
  ] @property)

(pair
  ":="
  value: (identifier) @variable)

(type
  (identifier) @type.builtin
  (#any-of? @type.builtin
    "integer" "decimal" "string" "bool" "time" "keyset" "guard" "list" "object" "table" "value" "unit"))

(type
  (identifier) @type
  (#not-any-of? @type
    "integer" "decimal" "string" "bool" "time" "keyset" "guard" "list" "object" "table" "value" "unit"))

; The special forms the compiler recognises by name.
(list
  .
  (identifier) @keyword.conditional
  (#any-of? @keyword.conditional "if" "cond"))

(list
  .
  (identifier) @keyword.operator
  (#any-of? @keyword.operator "and" "or"))

(list
  .
  (identifier) @keyword.exception
  (#any-of? @keyword.exception "enforce" "enforce-one" "try" "error"))

(list
  .
  (identifier) @keyword
  (#any-of? @keyword "with-capability" "do" "suspend" "resume" "yield"))

(list
  .
  (identifier) @function.call
  (#not-any-of? @function.call
    "if" "cond" "and" "or" "enforce" "enforce-one" "try" "error" "with-capability" "do" "suspend" "resume" "yield"))

(list
  .
  (qualified_identifier
    (identifier) @function.call .))

(list
  .
  (dynamic_identifier
    (identifier) @function.call .))

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  ":"
  "::"
  "."
] @punctuation.delimiter

":=" @operator
