# Spec LINK.2: Passing messages between applications

- **Owning plan:** [LINK.2](../PLAN.md#link2--passing-messages-between-applications).
- **Branch:** `feat/link-2-passing`.
- **Decisions approved:** 2026-12-30: LM1 to LM11 in [Appendix B](../PLAN.md#appendix-b-decisions-for-link2).

## Goal

An application on one paired computer makes ordinary requests to an application on another.

## Design

[The protocol](../PROTOCOL.md#passing-connections) and [the commands](../COMMANDS.md) hold the design. No new dependency.

## Out of scope

Finding computers, login start, installers, releases, a change to any other application, and how the Engine gets a token from the Engine on another computer.

## Checks

Tests in `tests/passing.rs` pass connections between real computers on the loopback address. They cover both directions, the refusals, restart, removal, the idle limit and the commands. CI passes on Ubuntu, Linux ARM64 and Windows.
