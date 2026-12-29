# The same steps on real and simulated computers

The simulated computers in `../os` are only worth something if they do what real ones do. This makes random steps on files and folders (open with every kind of access and sharing, write, move, delete, ask for the name of an open file), here and there, and compares each answer and all that is in the folder afterwards. A difference is a mistake in the simulator.

- Linux: `cargo run --release -p same -- SECONDS [SEED]`
- Windows: `cargo run --release -p same -- SECONDS SEED FILE` writes down what Windows does. On Linux, `cargo run --release -p same -- check FILE` compares that. GitHub does both after every push. `windows.txt.gz` is a short recording, for a check without Windows.

Not compared yet: change reports, rights, and what a power cut leaves (`tools/powercut` measures that).
