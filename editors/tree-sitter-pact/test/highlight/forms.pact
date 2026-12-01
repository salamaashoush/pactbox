(module coin GOVERNANCE
; <- punctuation.bracket
;^^^^^ keyword
;      ^^^^ type
;           ^^^^^^^^^^ function
  @model [(defproperty conserves-mass (x:integer) (= x 0))]
  ; <- attribute
  ;        ^^^^^^^^^^^ keyword
  ;                    ^^^^^^^^^^^^^^ function
  (use util.guards)
  ;^^^ keyword
  ;    ^^^^ type
  ;         ^^^^^^ type
  (defschema account balance:decimal guard:guard)
  ;          ^^^^^^^ type
  ;                  ^^^^^^^ property
  ;                          ^^^^^^^ type.builtin
  (deftable accounts:{account})
  ;         ^^^^^^^^ constant
  ;                   ^^^^^^^ type
  (defun transfer (sender:string amount:decimal)
  ;      ^^^^^^^^ function
  ;                ^^^^^^ variable.parameter
    (with-default-read accounts sender { "balance": 0.0 } { "balance" := bal }
    ;^^^^^^^^^^^^^^^^^ function.call
    ;                                    ^^^^^^^^^ property
    ;                                                                    ^^^ variable
      (if (and (> bal amount) true)
      ;^^ keyword.conditional
      ;    ^^^ keyword.operator
        (enforce false "low")
        ;^^^^^^^ keyword.exception
        (with-capability (TRANSFER sender) (util.guards.check bal)))))
        ;^^^^^^^^^^^^^^^ keyword
        ;                                   ^^^^ type
        ;                                               ^^^^^ function.call
  (defun noop:unit ()
  ;      ^^^^ function
  ;           ^^^^ type.builtin
    (transfer "alice" 1.0)))
    ;^^^^^^^^ function.call
