(module read-only-test g
  (defcap g () true)

  (defschema sc a:integer b:string)
  (deftable tbl:{sc})

  (defcap ENFORCE_ME (a:integer) true)

  (defun write-entry (k:string a:integer b:string)
    (write tbl k {"a":a, "b":b})
  )

  (defun read-entry (k:string)
    (read tbl k)
  )

  (defun write-then-read (k:string a:integer b:string)
    (write-entry k a b)
    (read-entry k)
  )

  (defun errors-on-write (k:string a:integer b:string)
    (pure (write-then-read k a b))
    )
  )
