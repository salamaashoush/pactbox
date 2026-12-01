(namespace "{{namespace}}")

(module {{name}} "{{namespace}}.admin"
  @doc "Messages by id."

  (defschema message
    text:string)

  (deftable messages:{message})

  (defun set-message:string (id:string text:string)
    @doc "Stores TEXT under ID."
    (write messages id { "text": text }))

  (defun get-message:string (id:string)
    @doc "The text stored under ID."
    (at "text" (read messages id)))
)

(if (read-msg "upgrade")
  "Upgraded {{name}}"
  (create-table messages))
