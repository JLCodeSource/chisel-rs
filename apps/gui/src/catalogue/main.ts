// The living catalogue: every component in every state, in the theme, density and motion the
// URL or the toolbar picks. The accessibility checks run against it.
import { mount } from "svelte";
import { applyLocale, applyPreferences, fromSearch } from "../lib/index.ts";
import Catalogue from "./Catalogue.svelte";

applyLocale("en");
const prefs = fromSearch(location.search);
applyPreferences(prefs);
mount(Catalogue, { target: document.getElementById("app")!, props: { initial: prefs } });
