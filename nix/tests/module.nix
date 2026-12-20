# Boots the module in a VM: the service starts, serves the app and renders
# the door display.
{ pkgs, module }:
pkgs.testers.runNixOSTest {
  name = "postamt-module";
  nodes.machine = {
    imports = [ module ];
    environment.systemPackages = [ pkgs.file ];
    services.postamt = {
      enable = true;
      settings.display = {
        subtitle = "Test";
        token_file = pkgs.writeText "token" "t0ken";
      };
    };
  };
  testScript = ''
    machine.wait_for_unit("postamt.service")
    machine.wait_for_open_port(7790)
    machine.succeed("curl -sf http://127.0.0.1:7790/ | grep -q Postamt")
    machine.succeed("curl -sf -X POST -H 'content-type: application/json' -d '{\"name\":\"Müller\"}' http://127.0.0.1:7790/api/neighbours")
    machine.fail("curl -sf http://127.0.0.1:7790/display.png")
    machine.succeed("curl -sf 'http://127.0.0.1:7790/display.png?token=t0ken' -o /tmp/d.png")
    machine.succeed("file /tmp/d.png | grep -q 'PNG image data, 1072 x 1448'")
  '';
}
