/**
 * Tree-sitter grammar for Pact, used only by editors for highlighting,
 * indentation and outline. The compiler's parser is crates/kda-pact-syntax.
 *
 * The grammar is deliberately permissive: everything is an s-expression,
 * and only the forms an outline or highlighter needs to name (definitions,
 * binders, parameter lists, type annotations) get their own nodes.
 */

const IDENT_START = /[a-zA-Z%#+\-_&$@<>=^?*!|/~]/;
const IDENT_CHAR = /[a-zA-Z0-9%#+\-_&$@<>=^?*!|/~]/;

module.exports = grammar({
  name: 'pact',

  extras: $ => [/\s/, $.comment],

  word: $ => $.identifier,

  rules: {
    source_file: $ => repeat($._element),

    _element: $ => choice(
      $._form,
      $.type_annotation,
      $.doc_annotation,
      $.model_annotation,
      $.annotation,
      ',',
    ),

    _form: $ => choice(
      $._definition,
      $.use,
      $.implements,
      $.bless,
      $.let,
      $.lambda,
      $.step,
      $.list,
      $.array,
      $.object,
      $._atom,
    ),

    _definition: $ => choice(
      $.module,
      $.interface,
      $.defun,
      $.defcap,
      $.defpact,
      $.defconst,
      $.defschema,
      $.deftable,
    ),

    _atom: $ => choice(
      $._name,
      $.number,
      $.string,
      $.symbol,
      $.boolean,
    ),

    _name: $ => choice(
      $.identifier,
      $.qualified_identifier,
      $.dynamic_identifier,
    ),

    module: $ => seq(
      '(',
      'module',
      field('name', $.identifier),
      repeat($._element),
      ')',
    ),

    interface: $ => seq(
      '(',
      'interface',
      field('name', $.identifier),
      repeat($._element),
      ')',
    ),

    defun: $ => function_like($, 'defun'),
    defcap: $ => function_like($, 'defcap'),
    defpact: $ => function_like($, 'defpact'),

    defconst: $ => seq('(', 'defconst', field('name', $.identifier), repeat($._element), ')'),
    defschema: $ => seq('(', 'defschema', field('name', $.identifier), repeat($._element), ')'),
    deftable: $ => seq('(', 'deftable', field('name', $.identifier), repeat($._element), ')'),

    use: $ => seq('(', 'use', field('module', $._name), repeat($._element), ')'),
    implements: $ => seq('(', 'implements', field('interface', $._name), repeat($._element), ')'),
    bless: $ => seq('(', 'bless', repeat($._element), ')'),

    let: $ => seq(
      '(',
      choice('let', 'let*'),
      field('bindings', $.binding_list),
      repeat($._element),
      ')',
    ),

    binding_list: $ => seq('(', repeat($.binding), ')'),

    binding: $ => seq(
      '(',
      field('name', $.identifier),
      repeat($._element),
      ')',
    ),

    lambda: $ => seq(
      '(',
      'lambda',
      field('parameters', $.parameter_list),
      repeat($._element),
      ')',
    ),

    step: $ => seq(
      '(',
      choice('step', 'step-with-rollback'),
      repeat($._element),
      ')',
    ),

    parameter_list: $ => seq('(', repeat(choice($.parameter, ',')), ')'),

    parameter: $ => seq(
      field('name', $.identifier),
      optional(field('type', $.type_annotation)),
    ),

    type_annotation: $ => seq(':', $.type),

    // `object{schema}` may be written `object {schema}`; prefer the
    // schema reading over a following object literal.
    type: $ => prec.right(choice(
      $.identifier,
      seq($.identifier, '{', $._name, '}'),
      seq('{', $._name, '}'),
      seq('[', optional($.type), ']'),
      seq('module', '{', commaSep1($._name), '}'),
      // Pact 4 spellings, still found in deployed code: `object:{schema}`,
      // `object:*`.
      seq($.identifier, ':', choice(seq('{', $._name, '}'), $.identifier)),
    )),

    doc_annotation: $ => seq('@doc', $.string),
    model_annotation: $ => seq('@model', $.property_list),

    // Model properties are free-form token trees: braces and colons need
    // not balance or pair up the way they do in code.
    property_list: $ => seq('[', repeat($._property), ']'),
    property_group: $ => seq('(', repeat($._property), ')'),
    defproperty: $ => seq('(', 'defproperty', field('name', $.identifier), repeat($._property), ')'),
    _property: $ => choice(
      $.defproperty,
      $.property_group,
      $.property_list,
      $._atom,
      $.keyword,
      '{', '}', ',', ':',
    ),
    keyword: _ => choice('let', 'let*', 'lambda'),
    annotation: _ => choice('@event', '@managed'),

    list: $ => seq('(', repeat($._element), ')'),
    array: $ => seq('[', repeat($._element), ']'),
    object: $ => seq('{', repeat(choice($.pair, $._form, ',', ':', ':=')), '}'),

    // `key: value` in an object literal, `key := name` in a binding.
    pair: $ => prec.right(1, seq(
      field('key', $._form),
      choice(':', ':='),
      field('value', $._form),
      optional(field('type', $.type_annotation)),
    )),

    qualified_identifier: $ => seq($.identifier, repeat1(seq('.', $.identifier))),
    dynamic_identifier: $ => seq($.identifier, '::', $.identifier),

    identifier: _ => token(seq(IDENT_START, repeat(IDENT_CHAR))),

    number: _ => token(prec(1, /-?[0-9]+(\.[0-9]+)?/)),

    // A backslash before whitespace opens a gap that a second backslash
    // closes, so it cannot escape the closing quote.
    string: _ => token(seq(
      '"',
      repeat(choice(
        /[^"\\]/,
        /\\[^\s]/,
        /\\\s+\\/,
      )),
      '"',
    )),

    symbol: _ => token(/'[a-zA-Z][a-zA-Z0-9\-_]*/),

    boolean: _ => choice('true', 'false'),

    comment: _ => token(/;[^\n]*/),
  },
});

function function_like($, keyword) {
  return seq(
    '(',
    keyword,
    field('name', $.identifier),
    optional(field('return_type', $.type_annotation)),
    field('parameters', $.parameter_list),
    repeat($._element),
    ')',
  );
}

function commaSep1(rule) {
  return seq(rule, repeat(seq(',', rule)));
}
