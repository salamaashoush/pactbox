(module
  name: (identifier) @name) @definition.module

(interface
  name: (identifier) @name) @definition.interface

(defun
  name: (identifier) @name) @definition.function

(defcap
  name: (identifier) @name) @definition.function

(defpact
  name: (identifier) @name) @definition.function

(defconst
  name: (identifier) @name) @definition.constant

(defschema
  name: (identifier) @name) @definition.class

(deftable
  name: (identifier) @name) @definition.constant

(list
  .
  [
    (identifier) @name
    (qualified_identifier
      (identifier) @name .)
    (dynamic_identifier
      (identifier) @name .)
  ]) @reference.call

(implements
  interface: [
    (identifier) @name
    (qualified_identifier
      (identifier) @name .)
  ]) @reference.implementation

(type
  (identifier) @name) @reference.type
