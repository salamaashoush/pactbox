(interface foo-callable

  (defun foo:integer (a:integer))

  (defun bar:integer (b:integer))
  )

(module is-not-reentrant g

  (defcap g () true)

  (defcap SENSITIVE () true)

  (defschema test-schema counter:integer)

  (deftable test-table:{test-schema})

  (defun calls-mref-foo (m:module{foo-callable})
    (with-capability (SENSITIVE)
      ; NAME IS TENTATIVE
      (m::foo 1)
      )
  )

  (defun calls-mref-bar (m:module{foo-callable})
    (with-capability (SENSITIVE)
      ; NAME IS TENTATIVE
      (m::bar 1)
      )
  )

  (defun read-only-foo ()
    (require-capability (SENSITIVE))
    (at "counter" (read test-table "foo"))
  )

  (defun modifies-bar ()
    (require-capability (SENSITIVE))
    (with-read test-table "bar"
     {"counter" := counter}
     (let*
      ((next (+ counter 1)))
        (update test-table "bar" {"counter": next})
        next
      )
    )
  )
  )
