// Nothing defines `t` here: the plugin replaces the call before this file is compiled.
declare function t(message: string): string;

const greeting: string = t("Hello");
if (greeting !== "Hola") throw new Error(`the plugin left ${greeting}`);
