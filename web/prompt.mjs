/**
 * What a console's output ends with when a shell waits at its prompt, root's or a user's.
 * Gentoo's bashrc ends it with a color, and BusyBox's shell may follow it with a question
 * about the cursor. crates/core/src/boot.rs has the same.
 */
export const PROMPT = /[#$](\x1b\[00m)? (\x1b\[6n)?$/;
