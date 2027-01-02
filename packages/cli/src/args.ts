/** The arguments after the command. Flags are taken out as they are read, so what is left are the positionals. */
export class Args {
  items: string[];

  constructor(items: string[]) {
    this.items = items;
  }

  opt(names: string[]): string | undefined {
    for (const n of names) {
      const i = this.items.indexOf(n);
      if (i >= 0) {
        const v = this.items[i + 1];
        this.items.splice(i, v === undefined ? 1 : 2);
        return v;
      }
    }
    return undefined;
  }

  has(name: string): boolean {
    const i = this.items.indexOf(name);
    if (i < 0) return false;
    this.items.splice(i, 1);
    return true;
  }

  shift(): string | undefined {
    return this.items.shift();
  }

  first(): string | undefined {
    return this.items[0];
  }

  joined(): string {
    return this.items.join(" ");
  }
}
