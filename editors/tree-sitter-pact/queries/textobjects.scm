(defun
  parameters: (parameter_list)
  (_)* @function.inside) @function.around

(defcap
  parameters: (parameter_list)
  (_)* @function.inside) @function.around

(defpact
  parameters: (parameter_list)
  (_)* @function.inside) @function.around

(lambda
  parameters: (parameter_list)
  (_)* @function.inside) @function.around

(defproperty
  name: (identifier)
  (_)* @function.inside) @function.around

; The first element after a module's name is its governance.
(module
  name: (identifier)
  .
  (_)
  (_)* @class.inside) @class.around

(interface
  name: (identifier)
  (_)* @class.inside) @class.around

(defschema
  name: (identifier)
  (_)* @class.inside) @class.around

(comment)+ @comment.around

(comment) @comment.inside
