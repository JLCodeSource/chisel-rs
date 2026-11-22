package harness

import (
	"fmt"
	"regexp"
	"strings"
)

var validTags = map[string]bool{"mvp": true, "viable": true, "parity": true}

var tagRe = regexp.MustCompile(`(?m)^//\s*conformance:tags\s+(.*)$\n(?://.*\n)*func (Test\w+)\(`)

// ParseTags extracts `// conformance:tags a b` comments directly preceding
// Test functions. Unknown tags are an error.
func ParseTags(src []byte) (map[string][]string, error) {
	out := map[string][]string{}
	for _, m := range tagRe.FindAllSubmatch(src, -1) {
		tags := strings.Fields(string(m[1]))
		for _, tag := range tags {
			if !validTags[tag] {
				return nil, fmt.Errorf("unknown tag %q on %s", tag, m[2])
			}
		}
		out[string(m[2])] = tags
	}
	return out, nil
}
