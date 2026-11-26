(module m g
  (defcap g () true)
  (defschema s a:integer b:string)
  (deftable t:{s})
  (defun put (k a b) (insert t k {"a": a, "b": b}))
  (defun get (k) (read t k))
  (defun upd (k a) (update t k {"a": a})))
(create-table t)
(put "x" 1 "one")
(put "y" 2 "two")
(upd "x" 10)
[(get "x") (keys t) (select t (where 'a (< 5))) (with-read t "y" {"b" := b} b)
 (with-default-read t "z" {"a": 0, "b": "d"} {"b" := b} b)
 (fold-db t (lambda (k o) true) (lambda (k o) k))]
----
(module m g
  (defcap g () true)
  (defschema s a:integer)
  (deftable t:{s})
  (defun put (k a) (insert t k {"a": a})))
(create-table t)
(put "x" 1)
(put "x" 2)
----
(module m g
  (defcap g () true)
  (defschema s a:integer)
  (deftable t:{s}))
(create-table t)
(insert t "x" {"a": "no"})
----
(module m g
  (defcap g () true)
  (defschema s a:integer)
  (deftable t:{s}))
(create-table t)
(update t "x" {"a": 1})
----
(module m g
  (defcap g () true)
  (defschema s a:integer)
  (deftable t:{s}))
(create-table t)
(read t "missing")
----
(module m g
  (defcap g () true)
  (defschema s a:integer)
  (deftable t:{s}))
(create-table t)
(try "d" (read t "missing"))
----
(module m g
  (defcap g () true)
  (defschema s a:integer)
  (deftable t:{s}))
(create-table t)
(try "d" (write t "k" {"a": 1}))
----
(module m g
  (defcap g () true)
  (defun f (x) (enforce (> x 0) "positive")))
(m.f -1)
----
(module m g
  (defcap g () true)
  (defun f (x:integer) x))
(m.f "a")
----
(module m g
  (defcap g () true)
  (defun f:string (x:integer) x))
(m.f 1)
----
(module m g
  (defcap g () true)
  (defun f (x y) (+ x y)))
(map (m.f 1) [1 2])
----
(module m g
  (defcap g () true)
  (defun f (x y) (+ x y)))
(m.f 1 2 3)
----
(module m g
  (defcap g () true)
  (defcap C (x:integer) @event true)
  (defun f () (with-capability (C 1) "ok")))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap C (x:integer) true)
  (defun f () (with-capability (C 1) (require-capability (C 1)))))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap C (x:integer) true)
  (defun f () (require-capability (C 1))))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap C (x:integer) true)
  (defun f () (try "caught" (require-capability (C 1)))))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap C (x:integer) true))
(with-capability (C 1) 1)
----
(module m g
  (defcap g () true)
  (defcap A () (compose-capability (B)))
  (defcap B () true)
  (defun f () (with-capability (A) (require-capability (B)))))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap B () true)
  (defun f () (compose-capability (B))))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap M (k:string amount:decimal) @managed amount mgr
    (enforce (> amount 0.0) "positive"))
  (defun mgr (managed requested)
    (let ((r (- managed requested)))
      (enforce (>= r 0.0) "exceeded") r))
  (defun f () (install-capability (M "a" 10.0))
    [(with-capability (M "a" 3.0) 1) (with-capability (M "a" 3.0) 2)]))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap M (k:string amount:decimal) @managed amount mgr true)
  (defun mgr (managed requested)
    (let ((r (- managed requested)))
      (enforce (>= r 0.0) "exceeded") r))
  (defun f () (install-capability (M "a" 1.0))
    (with-capability (M "a" 3.0) 1)))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap O () @managed true)
  (defun f () (install-capability (O))
    (with-capability (O) 1) (with-capability (O) 2)))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap U () true)
  (defun f () (install-capability (U))))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap E (a:integer) @event true)
  (defun f () (emit-event (E 1)) (emit-event (E 2)) "done"))
(m.f)
----
(module m g
  (defcap g () true)
  (defcap E (a:integer) true)
  (defun f () (emit-event (E 1))))
(m.f)
----
(module m g
  (defcap g () true)
  (defun f () (g2))
  (defun g2 () (f)))
----
(module m g
  (defcap g () true)
  (defconst X 10)
  (defconst Y (* X 2))
  (defun f () [X Y]))
(m.f)
----
(module m g
  (defcap g () true)
  (defun f () (create-user-guard (ug 1)))
  (defun ug (x) (enforce (= x 1) "bad")))
[(m.f) (enforce-guard (m.f))]
----
(module m g
  (defcap g () true)
  (defun f () (create-user-guard (ug 2)))
  (defun ug (x) (enforce (= x 1) "bad")))
(enforce-guard (m.f))
----
(module m g
  (defcap g () true)
  (defcap C (x:integer) true)
  (defun f () (create-capability-guard (C 1)))
  (defun h () (with-capability (C 1) (enforce-guard (f)))))
[(m.h) (create-principal (m.f))]
----
(module m g
  (defcap g () true)
  (defcap C (x:integer) true)
  (defun f () (enforce-guard (create-capability-guard (C 1)))))
(m.f)
----
(module m g
  (defcap g () true)
  (defpact p (x)
    (step (yield {"v": x}))
    (step (resume {"v" := v} (+ v 1)))))
(m.p 1)
----
(module m g
  (defcap g () true)
  (defpact p (x)
    (step-with-rollback (yield {"v": x}) "rb")
    (step "s2")))
[(m.p 1) (pact-id)]
----
(module m g
  (defcap g () true)
  (defpact p () (step 1) (step 2)))
(m.p)
(m.p)
----
(module m g
  (defcap g () true)
  (defun f () 1))
(acquire-module-admin m)
----
(module m 'ks
  (defun f () 1))
----
(define-keyset "ks1" (read-keyset "ks"))
----
(define-keyset "ns.ks1" (read-keyset "ks"))
----
(define-namespace "ns1" (read-keyset "ks") (read-keyset "ks"))
----
(define-namespace "ns1" (create-user-guard (identity 1)) (read-keyset "ks"))
----
(module m g
  (defcap g () true)
  (defun f () (describe-table t))
  (defschema s a:integer)
  (deftable t:{s}))
(describe-table t)
----
(module m g
  (defcap g () true)
  (defun f () (create-table t))
  (defschema s a:integer)
  (deftable t:{s}))
(m.f)
----
(module m g
  (defcap g () true)
  (defun f (x:integer) (if (> x 0) (+ 1 (f (- x 1))) 0)))
----
(interface i (defun f:integer (x:integer)) (defconst C 1))
(module m g (implements i) (defcap g () true) (defun f:integer (x:integer) (* x i.C)))
(m.f 3)
----
(interface i (defun f:integer (x:integer)))
(module m g (implements i) (defcap g () true) (defun f:integer (x:integer) (* x 2)))
(module n g (defcap g () true) (defun call (r:module{i}) (r::f 4)))
(n.call m)
----
(module m g
  (defcap g () true)
  (defun f () (with-capability (g) (enforce false "inner"))))
(m.f)
----
(module m g (defcap g () true) (defun f () 1))
(module m g (defcap g () true) (defun f () 2))
(m.f)
----
(module m g (defcap g () (enforce false "no upgrade")) (defun f () 1))
(module m g (defcap g () true) (defun f () 2))
----
(module m g (defcap g () true) (defun f () (with-capability (C) 1)) (defcap C () (with-capability (g) 1)))
----
(module m g (defcap g () true)
  (defun f (x) (let ((y (* x 2))) (enforce (< y 5) (format "too big: {}" [y])))))
(m.f 3)
----
(module m g (defcap g () true)
  (defun f () (yield {"a": 1})))
(m.f)
----
(module m g (defcap g () true)
  (defun f () (with-capability (C) 1))
  (defcap C () (install-capability (C))))
(m.f)
