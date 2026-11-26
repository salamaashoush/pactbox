import { constants } from 'fs';
import { access } from 'fs/promises';
import * as os from 'os';
import * as path from 'path';

const EXE = process.platform === 'win32' ? '.exe' : '';

async function executable(file: string): Promise<boolean> {
  try {
    await access(file, process.platform === 'win32' ? constants.F_OK : constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

/**
 * The `pact` to run: a configured path as given, or a bare name looked up
 * on `PATH` and then in Cargo's install directory, where
 * `cargo install` puts it but which an editor started from a desktop
 * launcher often lacks on its `PATH`.
 */
export async function findPact(configured: string): Promise<string | undefined> {
  if (configured.includes('/') || configured.includes('\\')) {
    return (await executable(configured)) ? configured : undefined;
  }
  const name = configured.endsWith(EXE) ? configured : configured + EXE;
  const cargoHome = process.env.CARGO_HOME ?? path.join(os.homedir(), '.cargo');
  const dirs = [...(process.env.PATH ?? '').split(path.delimiter).filter((d) => d !== ''), path.join(cargoHome, 'bin')];
  for (const dir of dirs) {
    const candidate = path.join(dir, name);
    if (await executable(candidate)) {
      return candidate;
    }
  }
  return undefined;
}

export const INSTALL_COMMAND = 'cargo install --locked --git https://github.com/salamaashoush/kadena-rs kda-pact-cli';
