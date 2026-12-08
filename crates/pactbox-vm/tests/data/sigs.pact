#keys [{"key": "K1"}]
(enforce-keyset (read-keyset "k1"))
----
#keys [{"key": "K1"}]
(enforce-keyset (read-keyset "both"))
----
#keys [{"key": "K1"}]
(enforce-keyset (read-keyset "any"))
----
#keys [{"key": "K1"}, {"key": "K2"}]
(enforce-keyset (read-keyset "both"))
----
#keys [{"key": "K1"}]
(define-keyset "ks1" (read-keyset "k1"))
(define-keyset "ks1" (read-keyset "k2"))
----
#keys [{"key": "K2"}]
(define-keyset "ks1" (read-keyset "k1"))
(define-keyset "ks1" (read-keyset "k2"))
----
#keys [{"key": "K1"}]
(define-keyset "ks1" (read-keyset "k1"))
(module m "ks1" (defun f () 1))
(module m "ks1" (defun f () 2))
(m.f)
----
#keys [{"key": "K1", "caps": [{"name": "m.C", "args": [{"int": 1}]}]}]
(module m g
  (defcap g () true)
  (defcap C (x:integer) (enforce-keyset (read-keyset "k1")))
  (defun f (x) (with-capability (C x) x)))
(m.f 1)
----
#keys [{"key": "K1", "caps": [{"name": "m.C", "args": [{"int": 1}]}]}]
(module m g
  (defcap g () true)
  (defcap C (x:integer) (enforce-keyset (read-keyset "k1")))
  (defun f (x) (with-capability (C x) x)))
(m.f 2)
----
#keys [{"key": "K1", "caps": [{"name": "m.T", "args": ["a", 5.0]}]}]
(module m g
  (defcap g () true)
  (defcap T (k:string amount:decimal) @managed amount mgr
    (enforce-keyset (read-keyset "k1")))
  (defun mgr (managed requested)
    (let ((r (- managed requested)))
      (enforce (>= r 0.0) "exceeded") r))
  (defun f (a) (with-capability (T "a" a) a)))
[(m.f 2.0) (m.f 3.0)]
----
#keys [{"key": "K1", "caps": [{"name": "m.T", "args": ["a", 5.0]}]}]
(module m g
  (defcap g () true)
  (defcap T (k:string amount:decimal) @managed amount mgr
    (enforce-keyset (read-keyset "k1")))
  (defun mgr (managed requested)
    (let ((r (- managed requested)))
      (enforce (>= r 0.0) "exceeded") r))
  (defun f (a) (with-capability (T "a" a) a)))
[(m.f 2.0) (m.f 4.0)]
----
#keys [{"key": "K1", "caps": [{"name": "m.T", "args": ["a", 5.0]}]}]
(module m g
  (defcap g () true)
  (defcap T (k:string amount:decimal) @managed amount mgr true)
  (defun mgr (managed requested) (- managed requested))
  (defun f () (install-capability (T "a" 1.0))))
(m.f)
----
#keys [{"key": "K1"}]
(module m g
  (defcap g () true)
  (defcap O () @managed (enforce-keyset (read-keyset "k1")))
  (defun f () (install-capability (O)) (with-capability (O) 1)))
(m.f)
----
#keys [{"key": "K1"}]
(define-namespace "ns1" (read-keyset "k1") (read-keyset "k1"))
(namespace "ns1")
(define-keyset "ns1.ks" (read-keyset "k1"))
(module m "ns1.ks" (defun f () (describe-namespace "ns1")))
[(m.f) (ns1.m.f)]
----
#keys [{"key": "K2"}]
(define-namespace "ns1" (read-keyset "k1") (read-keyset "k1"))
(namespace "ns1")
(module m g (defcap g () true) (defun f () 1))
----
#keys [{"key": "K1"}]
(define-namespace "ns1" (read-keyset "k1") (read-keyset "k1"))
(define-namespace "ns1" (read-keyset "k2") (read-keyset "k2"))
(define-namespace "ns1" (read-keyset "k1") (read-keyset "k1"))
----
#keys [{"key": "K1", "caps": [{"name": "pact.DEFINE_KEYSET", "args": ["ks1"]}]}]
(define-keyset "ks1" (read-keyset "k1"))
(define-keyset "ks1" (read-keyset "k2"))
----
#keys [{"key": "K1", "caps": [{"name": "m.C", "args": []}]}]
(module m g
  (defcap g () true)
  (defcap C () true)
  (defun f () (enforce-keyset (read-keyset "k1"))))
(m.f)
----
#keys [{"key": "K1"}]
(module m g
  (defcap g () true)
  (defcap O () @managed true)
  (defun f () (install-capability (O)) (enforce-keyset (read-keyset "k1"))))
(m.f)
----
#keys [{"key": "K1"}]
(create-principal (read-keyset "k1"))
----
#keys [{"key": "K1"}]
[(create-principal (read-keyset "both")) (create-principal (keyset-ref-guard "ks1"))]
----
#keys [{"key": "K1"}]
(define-keyset "ks1" (read-keyset "k1"))
[(create-principal (keyset-ref-guard "ks1")) (enforce-guard "ks1") (describe-keyset "ks1")]
----
#keys [{"key": "K1", "caps": [{"name": "m.M", "args": ["a", {"int": 10}]}]}, {"key": "K2", "caps": [{"name": "m.M", "args": ["a", {"int": 5}]}]}]
(module m g
  (defcap g () true)
  (defun mgr:integer (have:integer want:integer) (enforce (>= have want) "short") (- have want))
  (defcap M (a:string amt:integer) @managed amt mgr true)
  (defun spend (n:integer) (with-capability (M "a" n) n)))
(m.spend 7)
----
#keys [{"key": "K1", "caps": [{"name": "m.M", "args": ["a", {"int": 5}]}]}, {"key": "K2", "caps": [{"name": "m.M", "args": ["a", {"int": 10}]}]}]
(module m g
  (defcap g () true)
  (defun mgr:integer (have:integer want:integer) (enforce (>= have want) "short") (- have want))
  (defcap M (a:string amt:integer) @managed amt mgr true)
  (defun spend (n:integer) (with-capability (M "a" n) n)))
(m.spend 7)
----
#keys [{"key": "K1", "caps": [{"name": "m.M", "args": ["a", {"int": 5}]}, {"name": "m.M", "args": ["a", {"int": 10}]}]}]
(module m g
  (defcap g () true)
  (defun mgr:integer (have:integer want:integer) (enforce (>= have want) "short") (- have want))
  (defcap M (a:string amt:integer) @managed amt mgr true)
  (defun spend (n:integer) (with-capability (M "a" n) n)))
(m.spend 3)
(m.spend 3)
----
#keys [{"key": "K1", "caps": [{"name": "m.M", "args": ["a", {"int": 10}]}, {"name": "m.M", "args": ["a", {"int": 5}]}]}]
(module m g
  (defcap g () true)
  (defun mgr:integer (have:integer want:integer) (enforce (>= have want) "short") (- have want))
  (defcap M (a:string amt:integer) @managed amt mgr true)
  (defun spend (n:integer) (with-capability (M "a" n) n)))
(m.spend 7)
