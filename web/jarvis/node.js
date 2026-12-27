// For Node only: directories of this computer in the guest. docs/host-files.md.
/** @import { Mount } from "./types.js" */
import { directMounts } from "./file-server.js";
import { storeMount } from "./file-store.js";

/**
 * Directories of this computer, for `mounts`. The program `jarvis-run` serves them: $JARVIS_RUN, or
 * the one on PATH.
 * @param {...string} specs `DIR[:/PATH][:ro]`. The path is /mnt if left out
 * @returns {Mount[]}
 */
export const hostDirectories = (...specs) => directMounts(specs);

/**
 * A /home that lasts, for `mounts`, kept in three files in a directory of this computer. For one
 * machine at a time.
 * @param {string} dir
 * @returns {Mount}
 */
export const keptHome = (dir) => storeMount(dir);
