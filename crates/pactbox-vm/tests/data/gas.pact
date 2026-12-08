(+ 1 2)
----
(+ 1.5 2.25)
----
(* 12345678901234567890 98765432109876543210)
----
(^ 2 10)
----
(^ 10 100)
----
(shift 1 64)
----
(- 7.0 2)
----
(/ 7.0 2)
----
(< 1 2)
----
(< 1.5 2.25)
----
(< "abc" "b")
----
(= [1 2 3] [1 2 3])
----
(= {"a": 1, "b": "x"} {"a": 1, "b": "x"})
----
(concat ["ab" "c"])
----
(format "{} {}" ["a" 12])
----
(show 1)
----
(show "ab")
----
(hash "hello")
----
(hash 1)
----
(hash [1 2])
----
(length "hello")
----
(take 2 [1 2 3])
----
(take -5 "abc")
----
(reverse [1 2 3])
----
(contains 2 [1 2 3])
----
(contains "b" "abc")
----
(sort [3 1 2])
----
(distinct [1 2 1])
----
(make-list 3 "a")
----
(enumerate 0 10)
----
(at "a" {"a": 1})
----
(map (lambda (x) x) [1 2 3])
----
(map (+ 1) [1 2 3])
----
(filter (lambda (x) true) [1 2])
----
(fold (+) 0 [1 2 3])
----
(zip (+) [1 2] [3 4])
----
(remove "a" {"a": 1, "b": 2})
----
(bind {"a": 1} {"a" := x} x)
----
(let ((x 1) (y 2)) [x y])
----
(try 1 (enforce false "x"))
----
(enforce-one "m" [false true])
----
(str-to-int "123")
----
(int-to-str 16 255)
----
(base64-encode "hello")
----
(parse-time "%Y-%m-%d" "2016-07-22")
----
(format-time "%Y" (time "2016-07-22T12:00:00Z"))
----
(hours 2)
----
(minutes 1.5)
----
(is-charset 0 "abc")
----
(str-to-list "abc")
----
(read-msg "a")
----
(define-keyset "ks" (read-keyset "ks"))
;;;
(create-principal (keyset-ref-guard "ks"))
----
(define-keyset "ks" (read-keyset "ks"))
----
(module m g (defcap g () true)
  (defschema s a:integer b:string)
  (deftable t:{s})
  (defun f (x) (* x 2))
  (defcap C (x:integer) @event true)
  (defun c () (with-capability (C 1) (require-capability (C 1)))))
(create-table t)
;;;
(m.f 3)
----
(module m g (defcap g () true)
  (defschema s a:integer b:string)
  (deftable t:{s}))
(create-table t)
;;;
(write t "a" {"a": 2, "b": "y"})
----
(module m g (defcap g () true)
  (defschema s a:integer b:string)
  (deftable t:{s}))
(create-table t)
(write t "a" {"a": 2, "b": "y"})
;;;
[(read t "a") (keys t) (select t (where 'a (= 2))) (update t "a" {"a": 3})]
----
(module m g (defcap g () true)
  (defcap C (x:integer) @event true)
  (defun c () (with-capability (C 1) (require-capability (C 1)))))
;;;
(m.c)
----
(module m g (defcap g () true)
  (defpact p (x) (step (yield {"a": x})) (step 2)))
;;;
(m.p 1)
----
(define-namespace "ns1" (read-keyset "ks") (read-keyset "ks"))
----
(module m g (defcap g () true)
  (defun f:[integer] (x:[integer]) x))
;;;
(m.f [1 2 3])
