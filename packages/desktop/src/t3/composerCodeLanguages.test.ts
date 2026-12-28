// Adapted from T3 Code composer-code-languages.test.ts (MIT, LICENSE-T3).
import {expect,it} from "bun:test";
import {codeLanguageEntry,languageOfInfoString,withInfoStringLanguage} from "./composerCodeLanguages.ts";
it("resolves aliases and preserves metadata after changing code language",()=>{
  expect(["ts","yml","TXT","C#"].map(name=>codeLanguageEntry(name)?.id)).toEqual(["typescript","yaml","","csharp"]);
  expect(languageOfInfoString("  ts title=file.ts")).toBe("ts");
  expect(withInfoStringLanguage("  ts title=file.ts","js")).toBe("  js title=file.ts");
  expect(withInfoStringLanguage("ts title=file.ts","")).toBe("text title=file.ts");
  expect(withInfoStringLanguage("ts","")).toBe("");
});
