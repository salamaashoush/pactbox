(module coin GOV
;       ^^^^ definition.module
  (defun transfer (a:string) (enforce-guard a))
  ;      ^^^^^^^^ definition.function
  ;                           ^^^^^^^^^^^^^ reference.call
  (defconst ROUNDING 12))
  ;         ^^^^^^^^ definition.constant
