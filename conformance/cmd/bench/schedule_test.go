package main

import "testing"

func TestComboName(t *testing.T) {
	if got := (Combo{Client: "rust", Server: "go"}).Name(); got != "rust-go" {
		t.Fatalf("got %q, want client-server order rust-go", got)
	}
}

func TestAllCombos(t *testing.T) {
	var names []string
	for _, c := range AllCombos() {
		names = append(names, c.Name())
	}
	want := []string{"go-go", "rust-go", "go-rust", "rust-rust"}
	if len(names) != len(want) {
		t.Fatalf("got %v", names)
	}
	for i := range want {
		if names[i] != want[i] {
			t.Fatalf("got %v, want %v", names, want)
		}
	}
}

func TestScheduleInterleaves(t *testing.T) {
	trials := Schedule(AllCombos(), 5)
	if len(trials) != 20 {
		t.Fatalf("got %d trials, want 20", len(trials))
	}
	counts := map[string]int{}
	for i, tr := range trials {
		counts[tr.Combo.Name()]++
		if i > 0 && trials[i-1].Combo == tr.Combo {
			t.Errorf("trials %d and %d run the same combo back to back", i-1, i)
		}
		if tr.Iteration != i/4 {
			t.Errorf("trial %d has iteration %d, want %d", i, tr.Iteration, i/4)
		}
	}
	for name, n := range counts {
		if n != 5 {
			t.Errorf("%s ran %d times, want 5", name, n)
		}
	}
}

func TestScheduleRotatesStart(t *testing.T) {
	trials := Schedule(AllCombos(), 2)
	if trials[0].Combo == trials[4].Combo {
		t.Fatal("every iteration starts with the same combo: position bias is not cancelled")
	}
}

func TestScheduleSingleCombo(t *testing.T) {
	if got := Schedule([]Combo{{Client: "go", Server: "go"}}, 3); len(got) != 3 {
		t.Fatalf("got %d trials", len(got))
	}
}

func TestParseCombos(t *testing.T) {
	got, err := ParseCombos("go-rust, rust-go")
	if err != nil || len(got) != 2 || got[0] != (Combo{Client: "go", Server: "rust"}) || got[1] != (Combo{Client: "rust", Server: "go"}) {
		t.Fatalf("got %v, %v", got, err)
	}
	if got, err := ParseCombos(""); err != nil || len(got) != 4 {
		t.Fatalf("empty means all: %v, %v", got, err)
	}
	if _, err := ParseCombos("go-java"); err == nil {
		t.Fatal("unknown combo accepted")
	}
}
