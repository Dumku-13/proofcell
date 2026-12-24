import js from "@eslint/js";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "src/api/generated", "test-results", "playwright-report"] },
  js.configs.recommended,
  {
    files: ["**/*.{ts,tsx}"],
    extends: [...tseslint.configs.strictTypeChecked],
    languageOptions: {
      parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname },
      globals: globals.browser,
    },
    plugins: { "react-hooks": reactHooks },
    rules: {
      ...reactHooks.configs.recommended.rules,
      // TanStack Virtual returns functions the React Compiler cannot memoize; we do not use the compiler.
      "react-hooks/incompatible-library": "off",
      "@typescript-eslint/restrict-template-expressions": ["error", { allowNumber: true }],
      "@typescript-eslint/no-confusing-void-expression": ["error", { ignoreArrowShorthand: true }],
      "@typescript-eslint/no-misused-promises": ["error", { checksVoidReturn: { attributes: false } }],
      // TanStack Router signals redirects and missing data by throwing plain objects.
      "@typescript-eslint/only-throw-error": "off",
      // Server data is rendered as text. Never let markup in.
      "no-restricted-syntax": [
        "error",
        {
          selector: "JSXAttribute[name.name='dangerouslySetInnerHTML']",
          message: "Responses from tested apps are hostile. Render text only.",
        },
        {
          selector: "AssignmentExpression[left.property.name=/^(innerHTML|outerHTML)$/]",
          message: "Responses from tested apps are hostile. Render text only.",
        },
      ],
    },
  },
  { files: ["dev/**/*.mjs", "eslint.config.js"], languageOptions: { globals: globals.node } },
  // Drives a browser from Node: its page functions run in the page.
  { files: ["e2e-real/**/*.mjs"], languageOptions: { globals: { ...globals.node, ...globals.browser } } },
);
