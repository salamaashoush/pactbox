(+ 1 2)
----
(+ 1.5 2)
----
(* 1.10 2)
----
(/ 7 -2)
----
(/ 1 0)
----
(/ 1.0 0)
----
(mod 7 -2)
----
(mod 7 0)
----
(^ 2 10)
----
(^ 2 -1)
----
(- 5)
----
(abs -1.50)
----
(round 2.5)
----
(round 1.255 2)
----
(floor -1.5)
----
(ceiling 1.2 1)
----
(round 1.5 -1)
----
(dec 3)
----
(= 1 1.0)
----
(= [1 2] [1 2])
----
(!= {"a": 1} {"a": 2})
----
(< 1 2.0)
----
(< "a" "b")
----
(> (time "2020-01-01T00:00:00Z") (time "2019-01-01T00:00:00Z"))
----
(not true)
----
(and true 1)
----
(or true 1)
----
(if 1 2 3)
----
(enforce 1 "x")
----
(enforce false 1)
----
(enforce-one "m" [])
----
(enforce-one "m" [false (enforce false "y") true])
----
(enforce-one "m" [false false])
----
(try 2 (enforce 1 "x"))
----
(try 2 (enforce false "x"))
----
(error "custom")
----
(+ 1)
----
(do (+ 1) 2)
----
((lambda (x:integer) x) "a")
----
(let ((x:integer "a")) x)
----
(1 2)
----
(length "abc")
----
(take 2 "abcd")
----
(take -5 "abc")
----
(drop -1 [1 2 3])
----
(take ["a" "c"] {"a": 1, "b": 2})
----
(reverse [1 2 3])
----
(contains 2 [1 2 3])
----
(contains "b" "abc")
----
(contains "a" {"a": 1})
----
(sort [3 1 2])
----
(sort [0.5 1 0.1])
----
(sort ["a"] [{"a": 2} {"a": 1}])
----
(distinct [1 2 1 1.0])
----
(make-list 3 "a")
----
(enumerate 0 10 3)
----
(enumerate 10 0 -4)
----
(enumerate 0 10 -1)
----
(at 1 [1 2 3])
----
(at 5 [1 2])
----
(at "b" {"a": 1})
----
(map (lambda (x) (* x x)) [1 2 3])
----
(filter (lambda (x) (> x 1)) [1 2 3])
----
(filter (lambda (x) 1) [1 2 3])
----
(fold (+) 0 [1 2 3])
----
(zip (+) [1 2 3] [4 5])
----
(remove "a" {"a": 1, "b": 2})
----
(bind {"a": 1, "b": 2} {"a" := x, "b" := y} (+ x y))
----
(typeof 1.0)
----
(typeof (lambda (x) x))
----
(typeof [1])
----
(identity 1)
----
(compose (+ 1) (* 2) 3)
----
(cond ((= 1 2) "a") ((= 1 1) "b") "c")
----
(concat ["a" "b" "c"])
----
(concat ["a" 1])
----
(format "{} and {}" ["a" 12])
----
(format "{} {}" [1])
----
(str-to-list "abc")
----
(int-to-str 16 255)
----
(int-to-str 64 65537)
----
(int-to-str 10 -1)
----
(str-to-int "123")
----
(str-to-int 16 "ff")
----
(str-to-int "1a")
----
(str-to-int "")
----
(str-to-int 64 "AQAB")
----
(is-charset 0 "abc")
----
(is-charset 2 "abc")
----
(base64-encode "hello")
----
(base64-decode "aGVsbG8")
----
(base64-decode "_w")
----
(show {"a": [1 "x" 2.0]})
----
(hash "hello")
----
(hash 1)
----
(hash [1 {"a": true}])
----
(time "2016-07-22T12:00:00Z")
----
(format-time "%Y-%m-%d %H:%M:%S" (time "2016-07-22T12:00:00Z"))
----
(parse-time "%Y-%m-%d" "2016-07-22")
----
(add-time (time "2016-07-22T12:00:00Z") 1.5)
----
(diff-time (time "2016-07-22T12:00:00Z") (time "2016-07-22T11:00:00Z"))
----
(hours 1)
----
(minutes 0.5)
----
(days 1.25)
----
(read-msg "a")
----
(read-msg)
----
(read-integer "a")
----
(read-decimal "b")
----
(read-string "c")
----
(read-string "zz")
----
(chain-data)
----
(tx-hash)
----
(pact-id)
----
(yield {"a": 1})
----
(create-principal (read-keyset "ks"))
----
(is-principal "k:abc")
----
(typeof-principal "r:foo")
----
(namespace "nope")
----
(describe-namespace "nope")
----
(list-modules)
----
(let ((f round)) (f 1.5 2))
----
(+ "a" 1)
----
(read-keyset "ks")
----
(enforce-keyset (read-keyset "ks"))
