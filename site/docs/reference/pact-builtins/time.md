---
title: "Time Builtins"
description: "UTC timestamp parsing, formatting, arithmetic (`add-time`, `diff-time`), and duration helpers (`days`, `hours`, `minutes`)."
---

<!-- Auto-generated from crates/kda-pact-repl/docs/builtins/Time/ by site/scripts/generate-pact-reference.mjs. Do not edit by hand. -->

# Time Builtins

UTC timestamp parsing, formatting, arithmetic (`add-time`, `diff-time`), and duration helpers (`days`, `hours`, `minutes`). Generated directly from `crates/kda-pact-repl/docs/builtins/Time/` — the exact documentation embedded in `pact repl`, `pact doc`, and the Pact 5 language server.

> **8 documented functions** in this category. Run `pact doc <name>` in your terminal or hover any symbol in your editor to inspect the same reference inline.

| Function | Summary |
| --- | --- |
| [`add-time`](#add-time) | Use `add-time` to add a specified number of `seconds` to a given `time`. |
| [`days`](#days) | Use `days` to specify a number of days. |
| [`diff-time`](#diff-time) | Use `diff-time` to compute the difference between `time1` and `time2` in seconds. |
| [`format-time`](#format-time) | Use `format-time` to format a `time` value using a specified `format`. |
| [`hours`](#hours) | Use the `hours` function to calculate a time duration in hours. |
| [`minutes`](#minutes) | Use `minutes` to represent a duration of a specified number of minutes. |
| [`parse-time`](#parse-time) | Use `parse-time` to construct a UTC formatted time string from an input time that uses the specified format. |
| [`time`](#time) | Use the `time` function to construct a time object from a UTC value using the ISO 8601 standard Universal Time Coordinated (UTC) date tim... |

---
## add-time

Use `add-time` to add a specified number of `seconds` to a given `time`.

### Basic syntax

To add `seconds` to a `time`, use the following syntax:

```pact
(add-time time seconds)
```

### Arguments

Use the following arguments to specify the `time` to which you want to add `seconds` using the `add-time` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `time` | time | Specifies the time to which you want to add `seconds`. |
| `seconds` | decimal or integer | Specifies the number of seconds to add to the `time`. |

### Return value

The `add-time` function returns the resulting time after adding the specified number of `seconds` to the specified `time`.

### Examples

The following example adds 120 seconds to the specified time "2024-06-22T12:00:00Z" in the Pact REPL:

```pact
pact> (add-time (time "2024-06-22T12:00:00Z") 120)
"2024-06-22T12:02:00Z"
```

In most cases, you use the `add-time` function in combination with other functions such `hours` or `minutes` as follows:

```pact
pact> (add-time (time "2024-06-22T12:00:00Z") (hours 1))
"2024-06-22T13:00:00Z"

(add-time (time "2024-06-26T12:00:00Z") (minutes 35))
"2024-06-26T12:35:00Z"
```

---

## days

Use `days` to specify a number of days. 
You can use this function in conjunction with the `add-time` function to add a specified number of days to a specified time.

### Basic syntax

To specify a number of days, use the following syntax:

```pact
(days n)
```

### Arguments

Use the following argument to specify the `n` number of days for the `days` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `n` | decimal or integer | Specifies the number of days to add. |

### Return value

The `days` function returns the number of seconds in the given number of days as a decimal value.

### Example

The following example demonstrates how to use the `days` function to return the number of seconds in one day as a decimal value:

```pact
(days 1)
86400.0
```

The following example demonstrates how to use the `days` function in combination with `add-time`:

```pact
(add-time (time "2024-07-22T12:00:00Z") (days 1))
"2024-07-23T12:00:00Z"
```

In this example, `(days 1)` adds one day to the specified time "2024-07-22T12:00:00Z" using the `add-time` function, enabling straightforward manipulation of time-based information in smart contracts.

---

## diff-time

Use `diff-time` to compute the difference between `time1` and `time2` in seconds.

### Basic syntax

To compute the difference between `time1` and `time2` in seconds, use the following syntax:

```pact
(diff-time time1 time2)
```

### Arguments

Use the following arguments to specify the times for the `diff-time` Pact function:

| Argument | Type | Description                                   |
|----------|------|-----------------------------------------------|
| `time1`    | time | Specifies the first time for the calculation.|
| `time2`    | time | Specifies the second time for the calculation.|

### Return value

The `diff-time` function returns the difference between `time1` and `time2` in seconds as a decimal.

### Examples

The following example demonstrates how to use the `diff-time` function to compute the difference between the times "16:00:00" and "09:30:00" in seconds:

```pact
pact> (diff-time (parse-time "%T" "16:00:00") (parse-time "%T" "09:30:00"))
23400.0
```

In this example, the function returns the result of this computation as a decimal, representing the time difference between the two specified times.

---

## format-time

Use `format-time` to format a `time` value using a specified `format`.
The `format-time` function is useful for converting time values to human-readable formats in Pact contracts.

The `format-time` function accepts format codes that are derived from the formatting time `strftime` function time templates.
For information about all of the time formats and specifiers, see [Time formats](/reference/pact-builtins/time).

The following table provides a summary of the most common time formatting codes:

| Format | Purpose |
| --- | --- |
| %Y | Year with no padding. |
| %m | Month of the year, zero-padded to two characters, "01"–"12" |
| %d | Day of the month, zero-padded to two characters, "01"–"31" |
| %H | Hour of the day using a 24-hour clock, zero-padded to two characters, "00"–"23" |
| %M | Minute of of the hour, zero-padded to two characters, "00"–"59" |
| %S | Second of the minute, zero-padded to two characters, "00"–"60" |

Note that two percentage characters (`%%`) are interpreted as a literal percentage sign (`%`), not a time formatting template.

### Basic syntax

To format a time value using a specified format, use the following syntax:

```pact
(format-time format time)
```

### Arguments

Use the following arguments to specify the format and time for the `format-time` Pact function:

| Argument | Type | Description |
|--------- |------|------------ |
| `format` | string | Specifies the format string for the time. |
| `time` | time | Specifies the time value to format. |

### Return value

The `format-time` function returns a new string with the formatted time value.

### Examples

The following example demonstrates how to use the `format-time` function to format the time value `(time "2016-07-22T12:00:00Z")` using the specified format:

```pact
pact> (format-time "%F" (time "2016-07-22T12:00:00Z"))
"2016-07-22"
```

In this example, `"%F"` is the format string specifying the format of the output.
The result of this operation is a formatted string representing the date in the format `YYYY-MM-DD`. 

The following example demonstrates how to replace the numeric representing the month of the year with the short name for the month:

```pact
pact> (format-time "%Y-%b-%d" (time "2024-07-24T13:30:45Z"))
"2024-Jul-24"
```

---

## hours

Use the `hours` function to calculate a time duration in hours.
You can use this function in combination with the `add-time` function to add a specific number of hours to a given time.

### Basic syntax

The syntax for the `hours` function is as follows:

```pact
(hours n)
```

### Arguments

Use the following argument to specify the number of hours for the duration using the `hours` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `n` | integer or decimal | Specifies the number of hours as either a decimal or an integer. |

### Return value

The `hours` function returns a decimal value representing the specified number of hours.

### Examples

The following example illustrates how to use the `hours` function with the `add-time` function to add three hours to the time represented by the string `"2024-07-22T12:00:00Z"`.

```pact
(add-time (time "2024-07-22T12:00:00Z") (hours 3))
"2024-07-22T15:00:00Z"
```

You can also use the `hours` function to convert hours specified as a integer or decimal to return the equivalent time in seconds.
For example, you can specify hours as an integer to return the number of seconds:

```pact
pact> (hours 3)
10800.0
```

In the following example, the `hours` function converts the decimal value 2.5 hours to the equivalent time in seconds.

```pact
pact> (hours 2.5)
9000.0
```

The `hours` function is useful for performing time calculations in Pact contracts, such as adding or subtracting specific durations from timestamps.

---

## minutes

Use `minutes` to represent a duration of a specified number of minutes.
You can use this function in combination with the `add-time` function to add a specific number of minutes to a given time.

### Basic syntax

To represent a duration of N minutes, use the following syntax:

```pact
(minutes n)
```

### Arguments

Use the following argument to specify the number of minutes for the duration using the `minutes` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `n` | `decimal` or `integer` | Specifies the number of minutes for the duration. |

### Return value

The `minutes` function returns the duration in decimal format.

### Examples

The following example demonstrates the use of `minutes` in combination with `add-time` in the Pact REPL:

```pact
pact> (add-time (time "2016-07-22T12:00:00Z") (minutes 1))
2016-07-22 12:01:00 UTC
```

---

## parse-time

Use `parse-time` to construct a UTC formatted time string from an input time that uses the specified format.

The `parse-time` function accepts format codes that are derived from the formatting time `strftime` function time templates.
For information about all of the time formats and specifiers, see [Time formats](/reference/pact-builtins/time).

The following table provides a summary of the most common time formatting codes:

| Format | Purpose |
| --- | --- |
| %Y | Year with no padding. |
| %m | Month of the year, zero-padded to two characters, "01"–"12" |
| %d | Day of the month, zero-padded to two characters, "01"–"31" |
| %H | Hour of the day using a 24-hour clock, zero-padded to two characters, "00"–"23" |
| %M | Minute of of the hour, zero-padded to two characters, "00"–"59" |
| %S | Second of the minute, zero-padded to two characters, "00"–"60" |

Note that two percentage characters (`%%`) are interpreted as a literal percentage sign (`%`), not a time formatting template.

### Basic syntax

To construct a UTC time string from a input time that uses a specified format, use the following syntax:

```pact
(parse-time format input)
```

### Arguments

Use the following arguments to specify the format and input time value for constructing time using the `parse-time` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `format` | string | Specifies the format for parsing the input time to construct the time as a UTC string. |
| `input` | string | Specifies the input time to be parsed. |

### Return value

The `parse-time` function returns a UTC formatted time constructed from the provided input value that uses the specified format.

### Examples

The following example demonstrates the use of `parse-time` in the Pact REPL:

```pact
pact> (parse-time "%F" "2024-11-06")
"2024-11-06T00:00:00Z"
```

In this example, the `parse-time` function constructs a UTC-formatted time value from the input value "2024-11-06".
The input string uses the `%Y-%m-%d` format specified in the ISO 8601 standard and identified with the "%F" format argument.

In the following example, the input string uses the %D and %T format specifiers for date and time:

```pact
(parse-time "%D %T" "11/07/24 08:09:10")
"2024-11-07T08:09:10Z"
```

The following example parses an input string that uses the abbreviated month name (%b), the day of the month as a zero-padded string (%d), and the full year (%Y) to a UTC time:

```pact
(parse-time "%b %d %Y %T" "Nov 07 2024 08:09:10")
"2024-11-07T08:09:10Z"
```

---

## time

Use the `time` function to construct a time object from a UTC value using the ISO 8601 standard Universal Time Coordinated (UTC) date time format: 

```text
%Y-%m-%dT%H:%M:%SZ
```

The UTC format is the default time format in Pact for all time-related functions.
Internally, the time object supports up to microsecond resolution.
However, the values returned from the Pact interpreter as JSON are serialized using the default format. 
If you need higher resolution, you can explicitly format times with the `%v` template and related codes.

### Basic syntax

To construct a time object from a UTC value, use the following syntax:

```pact
(time UTC)
```

### Arguments

Use the following argument to specify the UTC value for constructing the time object using the `time` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `UTC` | string | Specifies the UTC value in ISO 8601 format `(%Y-%m-%dT%H:%M:%SZ)`. |

### Return value

The `time` function returns a time object constructed from the provided UTC value.

### Examples

The following example demonstrates how to use the `time` function in the Pact REPL. 
This example constructs a time object from the UTC value `"2016-07-22T11:26:35Z"`:

```pact
pact> (time "2016-07-22T11:26:35Z")
2016-07-22 11:26:35 UTC
```

This example illustrates how to use the `time` function to create a time object from a UTC value using the ISO 8601 format in Pact.
