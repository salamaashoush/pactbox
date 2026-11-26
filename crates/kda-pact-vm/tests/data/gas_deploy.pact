(module m g (defcap g () true) (defun f () 1))
----
(module m g (defcap g () true)
  (defschema s a:integer b:string)
  (deftable t:{s})
  (defconst X 10)
  (defun f (x) (* x X))
  (defcap C (x:integer) @event true)
  (defcap M (a:decimal) @managed a mgr true)
  (defun mgr (a b) (- a b))
  (defpact p () (step 1) (step-with-rollback 2 3))
  (defun c () (with-capability (C 1) (require-capability (C 1)))))
----
(module m g (defcap g () true) (defun f () 1))
;;;
(module n g (defcap g () true) (defun h () (m.f)) (defun k () (+ (h) (m.f))))
----
(interface i (defun f:integer (x:integer)) (defconst K 1) (defschema s a:integer))
----
(interface i (defun f:integer (x:integer)))
;;;
(module m g (implements i) (defcap g () true) (defun f:integer (x:integer) x))
