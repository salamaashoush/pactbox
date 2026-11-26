(module dp1 g
  (defcap g () true)
  (defpact p (x)
    (step (yield {"v": x}))
    (step (resume {"v" := v} (+ v 1)))
    (step "done")))
(dp1.p 1)
----
#cont 1 false 0
----
#cont 2 false 0
----
#cont 2 false 0
====
(module dp2 g
  (defcap g () true)
  (defpact p ()
    (step-with-rollback "s0" "rb0")
    (step "s1")))
(dp2.p)
----
#cont 0 true 0
----
#cont 1 false 0
====
(module dp3 g
  (defcap g () true)
  (defpact p () (step "a") (step "b")))
(dp3.p)
----
#cont 0 false 0
----
#cont 5 false 0
----
#cont 1 true 0
====
(module dp4 g
  (defcap g () true)
  (defpact child () (step (pact-id)) (step "c1"))
  (defpact parent () (step (child)) (step (child))))
(dp4.parent)
----
#cont 1 false 0
====
(module dp5 g
  (defcap g () true)
  (defpact p () (step (yield {"a": 1} "1")) (step 2)))
(dp5.p)
----
#cont 1 false 0
====
(module dp6 g
  (defcap g () true)
  (defschema s a:integer)
  (deftable t:{s})
  (defpact p () (step (insert t "k" {"a": 1})) (step (read t "k"))))
(create-table t)
(dp6.p)
----
#cont 1 false 0
====
(module up g (defcap g () true) (defun f () 1))
----
(module up g (defcap g () true) (defun f () 2))
----
(up.f)
