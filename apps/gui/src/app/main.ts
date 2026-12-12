// The shell page: what the control plane serves first, with sample content until the views
// of slice C4 replace it.
import { mount } from "svelte";
import { applyLocale, applyPreferences, fromSearch } from "../lib/index.ts";
import App from "./App.svelte";

applyLocale("en");
applyPreferences(fromSearch(location.search));
mount(App, { target: document.getElementById("app")! });
