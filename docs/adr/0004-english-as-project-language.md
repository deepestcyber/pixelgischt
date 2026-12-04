# 4. English as project language

Date: 2026-12-04

## Status

Accepted

## Context

The team is German speaking. A codebase or interface that mixes languages is
harder to read and maintain than one that commits to a single language.
pixelgischt is meant to attract contributors who run sailors or write games,
not all of whom speak German.

## Decision

English is the language of code, documentation and the application itself.

- Code: crate, module, type, function and variable names, comments, doc
  comments, test names, commit messages.
- Documentation: everything under `docs/`, including these ADRs, and READMEs.
- Application: all text pixelgischt itself shows, such as the player
  controller in the browser, error messages and logs.
- British English is accepted as well as American English. Existing text is not
  changed just to switch between the two.
- Games written for pixelgischt are not part of the engine and may use any
  language.

## Consequences

- One language throughout, with no guessing how a concept is spelled.
- No translation layer for application text for now.
- Mixed British and American spelling may occur; it is not treated as an error.
