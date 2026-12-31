// AGY, Pi and OMP do not update a plugin from GitHub by themselves. Once a day, a new session
// starts the host's own update command in the background. It fetches the latest release from the
// stable branch, and the next session loads the result.
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const DAY = 24 * 60 * 60 * 1000;

/** True for one caller a day. The first call only records the time: the plugin is then new. */
export function claim(stamp, now = Date.now()) {
  const due = file => now - fs.statSync(file).mtimeMs >= DAY;
  if (!fs.existsSync(stamp)) {
    fs.mkdirSync(path.dirname(stamp), { recursive: true });
    fs.writeFileSync(stamp, "");
    return false;
  }
  if (!due(stamp)) return false;
  // Only one of several sessions that start together can rename the old file.
  const claimed = stamp + "." + process.pid;
  fs.renameSync(stamp, claimed);
  const won = due(claimed);
  fs.writeFileSync(stamp, "");
  fs.rmSync(claimed);
  return won;
}

/** Never throws: a failed update leaves the installed version in place until the next day. */
export function autoUpdate(stamp, command) {
  try {
    if (process.env.MARSHAL_AUTO_UPDATE === "0" || !claim(stamp)) return;
    const child = spawn(command, { shell: true, detached: true, stdio: "ignore" });
    child.on("error", () => {});
    child.unref();
  } catch {
    // Another session took the turn, or the directory is not writable.
  }
}
