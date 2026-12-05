(at 5 [1 2])
----
(at "b" {"a": 1})
----
(+ 1 "a")
----
(enforce 1 "x")
----
(enforce false 1)
----
(and true 1)
----
(/ 1 0)
----
(1 2)
----
(let ((f round)) (f 1.5 2))
----
(do (+ 1) 2)
----
(pact-id)
----
(yield {"a": 1})
----
(read-msg "zz")
----
(enforce-keyset (read-keyset "ks"))
----
(module m g (defcap g () true) (defcap C (x:integer) true) (defun f () (require-capability (C 1))))
(m.f)
----
(module m g (defcap g () true) (defcap C (x:integer) true))
(with-capability (C 1) 1)
----
(module m g (defcap g () true) (defschema s a:integer) (deftable t:{s}))
(create-table t)
(insert t "k" {"a": "x"})
----
(module m g (defcap g () true) (defschema s a:integer) (deftable t:{s}))
(create-table t)
(insert t "k" {"a": 1})
(insert t "k" {"a": 1})
----
(module m g (defcap g () true) (defschema s a:integer) (deftable t:{s}))
(create-table t)
(read t "zz")
----
(module m g (defcap g () true) (defun f (x:integer) x))
(m.f "a")
----
(module m g (defcap g () true) (defcap O () @managed true) (defun f () (install-capability (O)) (with-capability (O) 1) (with-capability (O) 2)))
(m.f)
----
(module m g (defcap g () true) (defcap U () true) (defun f () (install-capability (U))))
(m.f)
----
(module m g (defcap g () true) (defcap C (x:integer) true) (defun f () (enforce-guard (create-capability-guard (C 1)))))
(m.f)
----
(namespace "nope")
----
(describe-keyset "nope")
----
(str-to-int "1a")
----
(format "{} {}" [1])
----
(enumerate 0 10 -1)
----
(module m g (defcap g () true) (defpact p () (step 1) (step 2)))
(m.p)
(m.p)
----
(hash-keccak256 ["*"])
----
(hash-keccak256 ["a"])
----
(hash-keccak256 ["YQ="])
----
(hash-keccak256 ["YWJjZA="])
----
(hash-keccak256 ["YQ=A"])
----
(hash-keccak256 ["Y Q"])
----
(hash-keccak256 ["YWJ+"])
----
(hash-keccak256 ["YR"])
----
(hash-keccak256 ["ABC"])
----
(hash-keccak256 ["A==="])
----
(hash-keccak256 ["===="])
----
(hash-keccak256 ["YWJj" "!!!!"])
