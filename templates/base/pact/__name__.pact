(namespace "{{namespace}}")

(module {{name}} GOVERNANCE
  @doc "Todo lists, one per account. A todo belongs to the account that created it, and only that account's guard can change it."

  (defcap GOVERNANCE ()
    @doc "Upgrading the module needs the project's admin keyset."
    (enforce-keyset "{{namespace}}.admin"))

  (defconst MAX-TITLE-LENGTH:integer 120
    @doc "The longest title a todo can have, in characters.")

  (defconst MAX-ID-LENGTH:integer 64
    @doc "The longest id a todo can have, in characters.")

  (defschema todo
    @doc "A todo of OWNER under the id ID. Rows cannot be deleted, so a removed todo keeps its row with REMOVED set and listings leave it out."
    id:string
    owner:string
    guard:guard
    title:string
    completed:bool
    removed:bool)

  (deftable todos:{todo})

  (defcap OWNER:bool (owner:string id:string)
    @doc "Held while changing OWNER's todo ID: the guard stored with it must pass."
    (enforce-guard (at 'guard (read todos (todo-key owner id)))))

  (defcap TODO_CREATED:bool (owner:string id:string title:string)
    @doc "OWNER created todo ID titled TITLE."
    @event
    true)

  (defcap TODO_TOGGLED:bool (owner:string id:string completed:bool)
    @doc "OWNER marked todo ID completed, or not completed."
    @event
    true)

  (defcap TODO_RENAMED:bool (owner:string id:string title:string)
    @doc "OWNER renamed todo ID to TITLE."
    @event
    true)

  (defcap TODO_REMOVED:bool (owner:string id:string)
    @doc "OWNER removed todo ID."
    @event
    true)

  (defun todo-key:string (owner:string id:string)
    @doc "The row key of OWNER's todo ID. An id has no colon, so the keys of two owners never collide."
    (format "{}:{}" [owner id]))

  (defun enforce-title:bool (title:string)
    @doc "Fails unless TITLE is a title a todo can have."
    (enforce (> (length title) 0) "A todo needs a title")
    (enforce
      (<= (length title) MAX-TITLE-LENGTH)
      (format "A title has at most {} characters" [MAX-TITLE-LENGTH])))

  (defun create-todo:string (owner:string id:string title:string guard:guard)
    @doc "Creates OWNER's todo ID titled TITLE, guarded by GUARD, which must be OWNER's own guard. An id stays taken once used, by a removed todo too."
    (enforce (validate-principal guard owner) "The owner must be the guard's principal")
    (enforce (> (length id) 0) "A todo needs an id")
    (enforce
      (<= (length id) MAX-ID-LENGTH)
      (format "An id has at most {} characters" [MAX-ID-LENGTH]))
    (enforce (not (contains ":" id)) "An id cannot contain ':'")
    (enforce-title title)
    (with-default-read todos (todo-key owner id)
      { 'id: "" }
      { 'id := taken }
      (enforce (= taken "") (format "Todo {} already exists" [id])))
    (insert todos (todo-key owner id)
      { 'id: id
      , 'owner: owner
      , 'guard: guard
      , 'title: title
      , 'completed: false
      , 'removed: false })
    ; OWNER reads the guard from the row, so it is acquired once the row
    ; exists: creating enforces the new guard under the same capability a
    ; signer scopes every other change to.
    (with-capability (OWNER owner id)
      (emit-event (TODO_CREATED owner id title)))
    id)

  (defun toggle-todo:bool (owner:string id:string)
    @doc "Marks OWNER's todo ID completed, or not completed again; returns whether it is completed now."
    (let ((completed (not (at 'completed (get-todo owner id)))))
      (with-capability (OWNER owner id)
        (update todos (todo-key owner id) { 'completed: completed })
        (emit-event (TODO_TOGGLED owner id completed)))
      completed))

  (defun rename-todo:string (owner:string id:string title:string)
    @doc "Gives OWNER's todo ID the title TITLE."
    (get-todo owner id)
    (enforce-title title)
    (with-capability (OWNER owner id)
      (update todos (todo-key owner id) { 'title: title })
      (emit-event (TODO_RENAMED owner id title)))
    title)

  (defun remove-todo:string (owner:string id:string)
    @doc "Removes OWNER's todo ID from the list."
    (get-todo owner id)
    (with-capability (OWNER owner id)
      (update todos (todo-key owner id) { 'removed: true })
      (emit-event (TODO_REMOVED owner id)))
    id)

  (defun get-todo:object{todo} (owner:string id:string)
    @doc "OWNER's todo ID; fails when there is none or it was removed. A read: call it with /local."
    (with-default-read todos (todo-key owner id)
      { 'removed: true }
      { 'removed := removed }
      (enforce (not removed) (format "No todo {} for {}" [id owner])))
    (read todos (todo-key owner id)))

  (defun get-todos:[object{todo}] (owner:string)
    @doc "OWNER's todos, removed ones left out. Chainweb runs select only in /local, so call it there."
    (select todos
      (and?
        (where 'owner (= owner))
        (where 'removed (= false)))))
)

(if (read-msg "upgrade")
  "Upgraded {{name}}"
  (create-table todos))
