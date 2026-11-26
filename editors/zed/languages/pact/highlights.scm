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

(interface
  name: (identifier) @type)

(defun
  name: (identifier) @function)

(defcap
  name: (identifier) @function)

(defpact
  name: (identifier) @function)

(defconst
  name: (identifier) @constant)

(defschema
  name: (identifier) @type)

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

(type
  (identifier) @type)

(list
  .
  (identifier) @function.call)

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
