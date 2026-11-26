(interface i (defun cb:integer ()))
(module a g (defcap g () true)
  (defschema s v:integer) (deftable t:{s})
  (defun put () (write t "k" {"v": 1}))
  (defun go (r:module{i}) (r::cb)))
(module b g (implements i) (defcap g () true)
  (defun cb:integer () (a.put) 1))
(create-table a.t)
(a.go b)
----
(interface i (defun cb:integer ()))
(module a g (defcap g () true)
  (defschema s v:integer) (deftable t:{s})
  (defun put () (write t "k" {"v": 1}))
  (defun go (r:module{i}) (r::cb)))
(module b g (implements i) (defcap g () true)
  (defun cb:integer () (a.put) 1))
(create-table a.t)
(b.cb)
----
(module m g (defcap g () true)
  (defcap E (x:integer) @event true)
  (defun f () (try 0 (with-capability (E 1) (enforce false "x")))))
(m.f)
----
(module m g (defcap g () true)
  (defcap C () true)
  (defun f () (with-capability (C) (try (require-capability (C)) (enforce false "x")))))
(m.f)
----
(module m g (defcap g () true)
  (defschema s v:integer) (deftable t:{s})
  (defun f () (pure (write t "k" {"v": 1}))))
(create-table t)
(m.f)
----
(module m g (defcap g () true)
  (defschema s v:integer) (deftable t:{s})
  (defun ug () (write t "k" {"v": 1})))
(create-table t)
(enforce-guard (create-user-guard (m.ug)))
----
(module m g (defcap g () true)
  (defschema s v:integer) (deftable t:{s})
  (defun f () (fold-db t (lambda (k o) (> (at "v" o) 1)) (lambda (k o) [k (at "v" o)]))))
(create-table t)
(write t "a" {"v": 1})
(write t "b" {"v": 2})
(write t "c" {"v": 3})
[(m.f) (select t ["v"] (constantly true)) (keys t)]
----
(module m g (defcap g () true)
  (defcap E (x:integer) @event true))
(module n g (defcap g () true)
  (defun f () (emit-event (m.E 1))))
(n.f)
----
(module m g (defcap g () true)
  (defcap B () true))
(module n g (defcap g () true)
  (defcap A () (compose-capability (m.B)))
  (defun f () (with-capability (A) 1)))
(n.f)
----
(module m g (defcap g () true) (defconst C 1) (defun f () 2))
(use m)
[C (f) m.C]
----
(define-namespace "ns" (read-keyset "ks") (read-keyset "ks"))
(namespace "ns")
(module m g (defcap g () true) (defun f () 1))
(namespace "")
[(ns.m.f) (describe-module "ns.m")]
----
(module m g (defcap g () true)
  (defun f (x) (enforce-one "none" [(enforce (= x 1) "a") (enforce (= x 2) "b")])))
[(m.f 2) (try "c" (m.f 3))]
----
(module m g (defcap g () true)
  (defcap C () true)
  (defun f () (enforce-one "m" [(with-capability (C) (enforce false "x")) (require-capability (C))])))
(m.f)
----
(module m g (defcap g () true)
  (defun f (x:object{s}) x)
  (defschema s a:integer))
[(m.f {"a": 1}) (m.f {"a": "b"})]
----
(module m g (defcap g () true)
  (defun f:object{s} () {"a": "x"})
  (defschema s a:integer))
(m.f)
----
(module m g (defcap g () true)
  (defun f (xs:[integer]) (length xs)))
[(m.f [1 2]) (m.f [1 "a"])]
----
(module m g (defcap g () true) (defconst X:integer "a"))
----
(module m g (defcap g () true)
  (defun f () (with-capability (g) (g2)))
  (defun g2 () (with-capability (g) 1)))
(m.f)
----
(module m g (defcap g () true)
  (defcap C () (h))
  (defun h () 1)
  (defun f () (with-capability (C) (h))))
(m.f)
----
(module m g (defcap g () true)
  (defcap C () (h))
  (defun h () (with-capability (D) 1))
  (defcap D () true)
  (defun f () (with-capability (C) 1)))
(m.f)
----
(module m g (defcap g () true)
  (defun f () (let ((x 1) (y (+ x 1))) (* x y))))
(m.f)
----
(module m g (defcap g () true)
  (defun f (a b c) [a b c]))
((m.f 1) 2 3)
----
(module m g (defcap g () true)
  (defun f (a b c) [a b c]))
(map (m.f 1 2) [3 4])
----
(module m g (defcap g () true)
  (defschema s a:integer) (deftable t:{s}))
(module m g (defcap g () true)
  (defschema s a:integer) (deftable t:{s}) (defun f () 1))
(create-table t)
----
(module m g (defcap g () true)
  (defschema s a:integer) (deftable t:{s}))
(create-table t)
(module m g (defcap g () true) (bless "abc")
  (defschema s a:integer) (deftable t:{s}) (defun f () 1))
----
(module m g (defcap g () true) (defun f () (describe-module "m")))
(m.f)
----
(list-modules)
----
(module m g (defcap g () true))
(describe-module "m")
----
1İ
----
(+ 1 2)
(+ 1 2İ)
----
[(exp 3) (exp 1.5) (ln 10) (ln 2.5) (sqrt 16) (sqrt 2.25) (sqrt 2)]
----
[(log 2 8) (log 10 1000.5) (log 2.5 100) (log 2 1000) (^ 2.0 0.5) (^ 1.5 3) (^ 10 2.5) (^ 2 -1.0)]
----
(ln 0)
----
(ln -1.5)
----
(sqrt -1)
----
(log 1 5)
----
(log -2 5)
----
(log 2 0)
----
(^ 0.0 -1)
----
(^ -8.0 0.5)
----
(exp 100000)
----
[(& 12 10) (| -12 10) (xor 12 -10) (~ 12) (shift 1 64) (shift 255 -4) (shift -1 3) (shift 1 18446744073709551617)]
----
(+ 1 (exp 1))
