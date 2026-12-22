# Third-party

What was learned from other projects. The code is our own; the numbers (hashes, offsets, layouts) come from them.

- **Deep Pockets** (https://github.com/tv7/DeepPockets, MIT, Copyright (c) 2026 Deep Pockets contributors): how the
  game's inventory tree is walked, the request that uses a thing up and the list of the story's items
  (`src/pockets.rs`, `src/game/pockets_act.rs`).
- **Kerosene** (https://github.com/ACDevkit/Kerosene, MIT): the inventory's records and the tables Deep Pockets' lists
  were made from.
- **Real Garages VI** (https://github.com/korpsicle/real-garages-vi, MIT): the mark of a car registered to the heroes
  (`src/story.rs`).

## The MIT licence

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
